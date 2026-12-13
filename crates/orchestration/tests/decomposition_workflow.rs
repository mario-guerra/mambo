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
use evidence::{
    EvidenceStore,
    telemetry::{RequestId, RequestReference},
};
use orchestration::decomposition::{
    DECOMPOSITION_LINT_GATE, DECOMPOSITION_TREE_ARTIFACT, DECOMPOSITION_TREE_SCHEMA_VERSION,
    DecompositionMachine, DecompositionRequest, DecompositionStageExecutionResponse,
    DecompositionTreeIndex, GATE_D_MACHINE_GATE, GATE_D_VIOLATIONS_ARTIFACT,
    decomposition_failed_stage, execute_decomposition_stage, run_decomposition_local,
    run_decomposition_local_with_checker, transform_tickets_response,
};
use orchestration::design_verify::{CheckerOutcome, DesignChecker};
use orchestration::workflow::TrustedRuntimeConfig;
use serde_json::json;
use sqlx::{PgPool, postgres::PgConnectOptions};
use stage_runner::{
    AccountedGatewayInvoker, GatewayReply, InvocationFailure, testing::ScriptedGateway,
};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

/// Rewrites a PostgreSQL URL's trailing database-name path segment,
/// preserving any query string (the same retarget convention
/// `crates/mambo-cli/tests/runs_cli.rs` uses for its disposable-database
/// harness).
fn retarget_database(url: &str, database: &str) -> String {
    let (prefix, tail) = url
        .rsplit_once('/')
        .expect("disposable test database URL holds a database path");
    match tail.split_once('?') {
        Some((_, query)) => format!("{prefix}/{database}?{query}"),
        None => format!("{prefix}/{database}"),
    }
}

/// No `runs` crate dependency is permitted for `orchestration` (ticket §5
/// permits none): this spawns the real `mambo runs show --json` CLI
/// surface — the same production binary an operator runs — rather than
/// linking `crates/runs` directly, exactly as `crates/evidence/tests/
/// postgres.rs`'s `run_mambo_evidence` helper already does for the
/// `evidence` CLI surface.
fn mambo(args: &[&str], writer_url: &str) -> std::process::Output {
    let mut command = if let Ok(binary) = std::env::var("MAMBO_TEST_BIN") {
        Command::new(binary)
    } else {
        let mut cargo = Command::new(env!("CARGO"));
        cargo
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
            .args(["run", "--quiet", "-p", "mambo-cli", "--"]);
        cargo
    };
    command
        .args(args)
        .env("FACTORY_WRITER_DATABASE_URL", writer_url)
        .output()
        .expect("spawn mambo")
}

/// A per-test PostgreSQL database created and dropped by the test itself,
/// following the artifact-store conformance convention. The live `factory`
/// database is never touched.
struct DisposableStore {
    database: String,
    writer: PgPool,
    writer_url: String,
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
        for sql in [
            include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
            include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
            include_str!("../../evidence/migrations/0001_evidence_store.sql"),
            include_str!("../../intake/migrations/0001_intake_records.sql"),
            include_str!("../../intake/migrations/0002_declared_ticket_path.sql"),
            // The queue-derivation surface (`mambo runs show`) joins the
            // approvals and model-attribution tables; the same set the
            // established `mambo-cli/tests/runs_cli.rs` harness applies.
            include_str!("../../approvals/migrations/0001_approvals.sql"),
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
        let writer_url = retarget_database(
            &std::env::var("MAMBO_TEST_WRITER_DATABASE_URL")
                .expect("explicit disposable test database URL"),
            &database,
        );
        Self {
            database,
            writer,
            writer_url,
            store,
        }
    }

    /// Executes one owner-privileged, parameterized fault-injection
    /// statement against this disposable database only. The writer role is
    /// deliberately granted no DELETE/UPDATE on `artifacts`
    /// (`crates/artifact-store/migrations/0001_artifact_store.sql` grants
    /// it SELECT and INSERT only), so post-stage tampering runs as the
    /// migrate role that owns the disposable database's tables — never
    /// against the live factory database.
    async fn fault_inject(&self, sql: &str, digest: &str) -> u64 {
        let owner = PgPool::connect_with(isolated_options(
            "MAMBO_TEST_MIGRATE_DATABASE_URL",
            &self.database,
        ))
        .await
        .unwrap();
        let affected = sqlx::query(sql)
            .bind(digest)
            .execute(&owner)
            .await
            .expect("authorized fault injection")
            .rows_affected();
        owner.close().await;
        affected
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
            writer_url: _,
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

/// The same ratified PRD, plus the two named invariants the stamping
/// fixtures cover (MAMBO-3-66). Both `(from: …)` references quote the
/// PRD's own P0 line, so both entries are well-formed under PRD004.
fn ratified_prd_with_invariants() -> String {
    format!(
        "{}\nNamed invariants:\n\
         - INV-1: The fixture widget is never created twice for one request. (from: {P0_LINE})\n\
         - INV-2: The fixture widget never leaves the queue without an outcome. \
         (from: {P0_LINE})\n",
        ratified_prd()
    )
}

/// A conforming ticket carrying the MAMBO-3-66 invariant stamp block.
fn stamped_ticket(ordinal: u32, depends: &str, stamps: &[&str]) -> String {
    let block = stamps
        .iter()
        .map(|id| format!("- {id}\n"))
        .collect::<String>();
    conforming_ticket(ordinal, depends).replacen(
        "## 3. Acceptance criteria",
        &format!("Invariants:\n{block}\n## 3. Acceptance criteria"),
        1,
    )
}

/// A conforming emission whose two tickets together stamp every invariant
/// `ratified_prd_with_invariants` declares.
fn stamped_tree_output() -> String {
    format!(
        "```verdict\nREPORT\n```\n\
         ===FILE: tickets/{NAMESPACE}-01.md===\n{}===END FILE===\n\
         ===FILE: tickets/{NAMESPACE}-02.md===\n{}===END FILE===\n\
         ===FILE: program-dag.json===\n{}\n===END FILE===\n",
        stamped_ticket(1, "none", &["INV-1"]),
        stamped_ticket(2, &format!("{NAMESPACE}-01"), &["INV-2"]),
        conforming_manifest()
    )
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
    /// The pinned target ref carries the real forty-hex commit id of the
    /// committed fixture checkout (ticket §0.8: never a hand-written
    /// placeholder), so the production pinned-checkout alignment that runs
    /// inside the context-snapshot stage (gap #59) succeeds against the
    /// fixture clone instead of abandoning the run before Gate D.
    fn request(&self, prd_ref: &str, prior_model_spend_usd: f64) -> DecompositionRequest {
        let commit_sha = self.git_commit_fixture();
        DecompositionRequest {
            request: self.program(),
            target_refs: vec![format!("fixture/repo@{commit_sha}")],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
            prd_ref: prd_ref.to_owned(),
            prior_model_spend_usd,
            rejection_note: None,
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
            local_publish_repository: None,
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
    /// MAMBO-3-66 (machine seam): the same local driver against a chosen
    /// ratified PRD, returning the terminal envelope together with every
    /// model prompt the run issued — the MAMBO-3-47 note-propagation
    /// precedent, applied to the PRD's named invariants.
    async fn run_with_prd(
        &self,
        store: &ArtifactStore,
        prd: &str,
        outputs: &[Result<String, InvocationFailure>],
    ) -> (EvidenceEnvelope, Vec<String>) {
        let prd_ref = store
            .put(
                prd.as_bytes(),
                "text/markdown",
                artifact_store::Provenance::Factory,
            )
            .await
            .expect("ratified PRD persists");
        let mut gateway = Self::gateway(outputs);
        let envelope = run_decomposition_local(
            self.request(&prd_ref, 0.0),
            &self.runtime(),
            &mut gateway,
            None,
            store,
        )
        .await
        .expect("decomposition run completes");
        (envelope, gateway.prompts)
    }
    /// MAMBO-3-63 (machine seam): the same local driver with the
    /// design-verify checker scripted, so a formal check's PASS, its
    /// refusal, and the revise loop that refusal drives are all exercised
    /// end to end without a host tool on `cargo test`'s execution path.
    async fn run_with_checker(
        &self,
        store: &ArtifactStore,
        prd: &str,
        outputs: &[Result<String, InvocationFailure>],
        checker: &mut ScriptedChecker,
    ) -> (EvidenceEnvelope, Vec<String>) {
        let prd_ref = store
            .put(
                prd.as_bytes(),
                "text/markdown",
                artifact_store::Provenance::Factory,
            )
            .await
            .expect("ratified PRD persists");
        let mut gateway = Self::gateway(outputs);
        let envelope = run_decomposition_local_with_checker(
            self.request(&prd_ref, 0.0),
            &self.runtime(),
            &mut gateway,
            None,
            store,
            checker,
        )
        .await
        .expect("decomposition run completes");
        (envelope, gateway.prompts)
    }

    /// MAMBO-3-47 AC3 (machine seam): the same local driver, but the
    /// request carries an operator's Gate-D rejection note. Returns the
    /// terminal envelope together with every model prompt the run issued,
    /// so the caller can prove the note reached the tickets-stage input.
    async fn run_with_rejection_note(
        &self,
        store: &ArtifactStore,
        note: &str,
        outputs: &[Result<String, InvocationFailure>],
    ) -> (EvidenceEnvelope, Vec<String>) {
        let prd_ref = store
            .put(
                ratified_prd().as_bytes(),
                "text/markdown",
                artifact_store::Provenance::Factory,
            )
            .await
            .expect("ratified PRD persists");
        let mut request = self.request(&prd_ref, 0.0);
        request.rejection_note = Some(note.to_owned());
        let mut gateway = Self::gateway(outputs);
        let envelope = run_decomposition_local(request, &self.runtime(), &mut gateway, None, store)
            .await
            .expect("rework run completes");
        (envelope, gateway.prompts)
    }
}

/// MAMBO-3-63: one `design-manifest.v1` block, as the architecture stage
/// is instructed to emit it. The kind id is the fence's info string, so
/// the declaration can never be honored as another kind's block.
fn design_manifest_block(components: serde_json::Value) -> String {
    format!(
        "```design-manifest.v1\n{}\n```\n",
        json!({"schema_version": "design-manifest.v1", "components": components})
    )
}

/// The architecture stage's scripted output: the REPORT verdict plus the
/// formal-risk declaration the design-verify step reads. The fixture
/// widget is one stateless component, so it declares `formal: none` with
/// the justification the step records as an explicit, audited skip.
fn architecture_output() -> Result<String, InvocationFailure> {
    Ok(format!(
        "```verdict\nREPORT\n```\n\n## Component Boundaries\n\nOne widget component.\n\n{}",
        design_manifest_block(json!([{
            "name": "widget",
            "formal": "none",
            "justification":
                "request-scoped assembly; holds no durable, concurrent or multi-writer state",
        }]))
    ))
}

/// An architecture whose one component declares `formal: required` and
/// ships the TLA+ spec and TLC config whose checked property names the
/// `INV-` id it verifies.
fn architecture_output_requiring_formal() -> Result<String, InvocationFailure> {
    Ok(format!(
        "```verdict\nREPORT\n```\n\n## Component Boundaries\n\nOne widget component.\n\n{}",
        design_manifest_block(json!([{
            "name": "widget",
            "formal": "required",
            "invariants": ["INV-1"],
            "spec": {
                "module": "Widget",
                "tla": "---- MODULE Widget ----\nVARIABLE made\n\n\
                        Init == made = 0\n\
                        Next == (made = 0 /\\ made' = 1) \\/ UNCHANGED made\n\
                        Spec == Init /\\ [][Next]_made\n\n\
                        \\* verifies INV-1\n\
                        NeverTwice == made \\in {0, 1}\n====\n",
                "cfg": "SPECIFICATION Spec\nINVARIANT NeverTwice\n",
            },
        }]))
    ))
}

/// A scripted design checker: the MAMBO-3-51 fake-supervisor posture, so
/// no host tool is ever on `cargo test`'s execution path. Each call
/// consumes the next scripted outcome and records the spec it was given.
struct ScriptedChecker {
    outcomes: Vec<Result<CheckerOutcome, String>>,
    seen: Vec<String>,
}
impl ScriptedChecker {
    fn new(outcomes: Vec<Result<CheckerOutcome, String>>) -> Self {
        Self {
            outcomes,
            seen: Vec::new(),
        }
    }
    fn holding() -> Self {
        Self::new(vec![Ok(CheckerOutcome {
            holds: true,
            transcript: "Model checking completed. No error has been found.\n".to_owned(),
        })])
    }
}
impl DesignChecker for ScriptedChecker {
    fn check(
        &mut self,
        component: &str,
        spec: &orchestration::design_manifest::ComponentSpec,
    ) -> Result<CheckerOutcome, String> {
        self.seen.push(format!("{component}:{}", spec.module));
        if self.outcomes.is_empty() {
            panic!("the scripted checker was called more times than it was scripted");
        }
        self.outcomes.remove(0)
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
                architecture_output(),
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
                architecture_output(),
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
                architecture_output(),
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

// ---------------------------------------------------------------------
// MAMBO-3-46: Gate-D independent validation, durable retry, topology.
// ---------------------------------------------------------------------

impl Fixture {
    /// A temporary Git fixture: commits the checkout's current working
    /// tree and returns the resulting forty-hex commit identifier, which
    /// the test uses as the pinned target reference (never a hand-written
    /// placeholder hex string).
    fn git_commit_fixture(&self) -> String {
        let repo_root = self.checkouts.path().join("fixture");
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(&repo_root)
                .status()
                .expect("git available on PATH");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "mambo-3-46-fixture@example.invalid"]);
        run(&["config", "user.name", "MAMBO-3-46 fixture"]);
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "MAMBO-3-46 fixture commit"]);
        let output = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&repo_root)
            .output()
            .expect("git rev-parse");
        assert!(output.status.success());
        let sha = String::from_utf8(output.stdout)
            .expect("git rev-parse is UTF-8")
            .trim()
            .to_owned();
        assert_eq!(sha.len(), 40, "HEAD must resolve to a forty-hex commit id");
        assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()));
        sha
    }

    fn gate_d_request(&self, prd_ref: &str, target_ref: &str) -> DecompositionRequest {
        DecompositionRequest {
            request: self.program(),
            target_refs: vec![target_ref.to_owned()],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
            prd_ref: prd_ref.to_owned(),
            prior_model_spend_usd: 0.0,
            rejection_note: None,
        }
    }
}

/// Drives one stage through the real production boundary
/// (`execute_decomposition_stage` against the real `ArtifactStore`) and
/// returns the raw, untransformed completion — the shape the credentialed
/// test needs so it can fault-inject *between* emission and the shared
/// Gate-D transformer, exactly as `execute_landed_decomposition_stage` and
/// `run_decomposition_local` do in production, except this test holds the
/// handoff open.
async fn drive_raw(
    machine: &mut DecompositionMachine,
    gateway: &mut ScriptedGateway,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> (
    orchestration::decomposition::DecompositionStageExecutionRequest,
    orchestration::decomposition::DecompositionStageExecutionResult,
) {
    let request = machine.stage_request().expect("a stage remains");
    let result =
        execute_decomposition_stage(request.clone(), gateway, None, None, request_ref, store)
            .await
            .expect("stage executes against the real store");
    (request, result)
}

async fn apply_transformed(
    machine: &mut DecompositionMachine,
    request: &orchestration::decomposition::DecompositionStageExecutionRequest,
    result: orchestration::decomposition::DecompositionStageExecutionResult,
    store: &ArtifactStore,
) -> orchestration::decomposition::DecompositionStageExecutionResult {
    let transformed = transform_tickets_response(request, result, store)
        .await
        .expect("the shared production transformer applies");
    machine
        .apply_response(DecompositionStageExecutionResponse::Completed(Box::new(
            transformed.clone(),
        )))
        .expect("the machine accepts the transformed response");
    transformed
}

/// AC/live-seam: the real `ArtifactStore`, the real `execute_tickets_stage`
/// (via `execute_decomposition_stage`), the real shared Gate-D transformer,
/// and the real `DecompositionMachine` together. A real tree is emitted,
/// one persisted ticket-member artifact is deleted through the disposable
/// database connection (the documented parameterized deletion), and the
/// shared transformer — invoked directly, only after this authorized
/// fault injection — persists `gate-d-violations.v1`, records it second
/// after the tree digest, and the retry request carries it forward
/// through the existing artifact map into the real retry stage's
/// `violations_context`. A passing retry then reaches `Pending`.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn gate_d_transformer_persists_failure_after_authorized_member_deletion() {
    let db = DisposableStore::create().await;
    let fixture = Fixture::new();
    let commit_sha = fixture.git_commit_fixture();
    let prd_ref = db
        .store
        .put(
            ratified_prd().as_bytes(),
            "text/markdown",
            artifact_store::Provenance::Factory,
        )
        .await
        .expect("ratified PRD persists");
    let request = fixture.gate_d_request(&prd_ref, &format!("fixture/repo@{commit_sha}"));
    let runtime = fixture.runtime();
    let mut machine = DecompositionMachine::new(request, &runtime).expect("machine");
    let program_id = uuid::Uuid::parse_str(PROGRAM_ID).expect("fixed program id");
    let request_id = RequestId::from_bytes(*program_id.as_bytes()).expect("program id is UUIDv7");
    let request_ref = RequestReference::new(request_id, None);
    let mut gateway = Fixture::gateway(&[
        architecture_output(),
        verdict("GO"),
        ok(conforming_tree_output()),
        ok(conforming_tree_output()),
    ]);

    // Seed, snapshot, architecture, critique(GO): applied as produced.
    for _ in 0..4 {
        let (_, result) = drive_raw(&mut machine, &mut gateway, &request_ref, &db.store).await;
        machine
            .apply_response(DecompositionStageExecutionResponse::Completed(Box::new(
                result,
            )))
            .expect("applies");
    }

    // The initial Tickets emission: captured raw, before the transformer.
    let (tickets_request, raw_result) =
        drive_raw(&mut machine, &mut gateway, &request_ref, &db.store).await;
    let tree_ref = raw_result
        .artifacts
        .get(DECOMPOSITION_TREE_ARTIFACT)
        .cloned()
        .expect("tree index artifact");
    let index: DecompositionTreeIndex =
        serde_json::from_slice(&db.get(&tree_ref).await.content).expect("typed tree index");
    let (victim_path, victim_digest) = index
        .files
        .iter()
        .find(|(path, _)| path.starts_with("tickets/"))
        .expect("at least one ticket member");
    let victim_path = victim_path.clone();
    let victim_digest = victim_digest.clone();

    // The documented, exact parameterized deletion of only the selected
    // member artifact row (never the tree index itself).
    let deleted = db
        .fault_inject("DELETE FROM artifacts WHERE digest = $1", &victim_digest)
        .await;
    assert_eq!(deleted, 1);

    let first_failure =
        apply_transformed(&mut machine, &tickets_request, raw_result, &db.store).await;
    let violations_ref = first_failure
        .artifacts
        .get(GATE_D_VIOLATIONS_ARTIFACT)
        .cloned()
        .expect("gate-d-violations.v1 is persisted on failure");
    assert_eq!(
        first_failure.record.artifacts.as_deref(),
        Some([tree_ref.clone(), violations_ref.clone()].as_slice()),
        "the violation reference is recorded second, after the tree digest"
    );
    let defects = first_failure
        .record
        .defects
        .as_deref()
        .expect("gate-d failure carries defects");
    assert!(
        defects.iter().any(|d| d.contains(&victim_path)),
        "the deleted member's path appears in the canonical findings: {defects:?}"
    );

    assert_eq!(machine.next_stage(), Some(StageName::Tickets));
    let retry_request = machine.stage_request().expect("retry request");
    assert_eq!(
        retry_request.artifacts.get(GATE_D_VIOLATIONS_ARTIFACT),
        Some(&violations_ref),
        "the retry request carries the persisted violation reference forward"
    );

    // The real retry stage executes and consumes the persisted violation
    // context, authoring a fresh, independently-passing tree.
    let retry_result = execute_decomposition_stage(
        retry_request.clone(),
        &mut gateway,
        None,
        None,
        &request_ref,
        &db.store,
    )
    .await
    .expect("retry stage executes");
    let retry_prompt = gateway.prompts.last().expect("retry invoked the gateway");
    assert!(
        retry_prompt.contains(&victim_path) || retry_prompt.contains("SELF-LINT REWORK"),
        "the retry prompt carries the persisted violation context forward"
    );
    let passing = apply_transformed(&mut machine, &retry_request, retry_result, &db.store).await;
    assert!(
        passing.record.defects.is_none(),
        "a clean retry carries no defects"
    );
    assert!(
        !passing.artifacts.contains_key(GATE_D_VIOLATIONS_ARTIFACT),
        "stale gate-d-violations.v1 is removed on a passing retry"
    );

    assert!(machine.next_stage().is_none());
    let envelope = machine.finish().expect("terminal envelope");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    orchestration::decomposition::validate_terminal_decomposition_envelope(&envelope)
        .expect("declared validation accepts the successful-retry topology");

    // Derived-queue precondition (§0 intake clarification item 1): a
    // request whose only evidence record is a terminal `Pending` envelope
    // with no later consumption sits at `awaiting-ratification`. The
    // ticket's Validation section (Live seams, "Queue derivation") requires
    // this to be proven by calling the real public `runs` queue-derivation
    // API, not by asserting a proxy over the raw evidence table. `runs` is
    // not a permitted new dependency for `orchestration` (ticket §5), so
    // this spawns the real `mambo runs show --json` binary — the exact
    // operator surface, backed by the same `runs::RunsStore::show` library
    // call — instead of linking the library directly.
    let bytes = serde_json::to_vec(&envelope).expect("envelope serializes");
    EvidenceStore::new(db.writer.clone())
        .append(&bytes)
        .await
        .expect("terminal evidence appends");
    let request_id = envelope.request_id.to_string();
    let output = mambo(&["runs", "show", &request_id, "--json"], &db.writer_url);
    assert!(
        output.status.success(),
        "mambo runs show failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let detail: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("runs show emits JSON");
    assert_eq!(
        detail["summary"]["queue"], "awaiting-ratification",
        "the real runs queue-derivation API places the unconsumed terminal \
         Pending record at awaiting-ratification: {detail}"
    );

    db.teardown().await;
}

/// AC: a repeated Gate-D failure escalates with gate name `gate-d-machine`
/// against the real production storage and transformation boundary.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn gate_d_transformer_escalates_on_repeated_failure() {
    let db = DisposableStore::create().await;
    let fixture = Fixture::new();
    let commit_sha = fixture.git_commit_fixture();
    let prd_ref = db
        .store
        .put(
            ratified_prd().as_bytes(),
            "text/markdown",
            artifact_store::Provenance::Factory,
        )
        .await
        .expect("ratified PRD persists");
    let request = fixture.gate_d_request(&prd_ref, &format!("fixture/repo@{commit_sha}"));
    let runtime = fixture.runtime();
    let mut machine = DecompositionMachine::new(request, &runtime).expect("machine");
    let program_id = uuid::Uuid::parse_str(PROGRAM_ID).expect("fixed program id");
    let request_id = RequestId::from_bytes(*program_id.as_bytes()).expect("program id is UUIDv7");
    let request_ref = RequestReference::new(request_id, None);
    let mut gateway = Fixture::gateway(&[
        architecture_output(),
        verdict("GO"),
        ok(conforming_tree_output()),
        ok(conforming_tree_output()),
    ]);
    for _ in 0..4 {
        let (_, result) = drive_raw(&mut machine, &mut gateway, &request_ref, &db.store).await;
        machine
            .apply_response(DecompositionStageExecutionResponse::Completed(Box::new(
                result,
            )))
            .expect("applies");
    }

    for attempt in 0..2 {
        let (tickets_request, raw_result) =
            drive_raw(&mut machine, &mut gateway, &request_ref, &db.store).await;
        let tree_ref = raw_result
            .artifacts
            .get(DECOMPOSITION_TREE_ARTIFACT)
            .cloned()
            .expect("tree index artifact");
        let index: DecompositionTreeIndex =
            serde_json::from_slice(&db.get(&tree_ref).await.content).expect("typed tree index");
        let (_, victim_digest) = index
            .files
            .iter()
            .find(|(path, _)| path.starts_with("tickets/"))
            .expect("at least one ticket member");
        let deleted = db
            .fault_inject("DELETE FROM artifacts WHERE digest = $1", victim_digest)
            .await;
        assert_eq!(deleted, 1);
        apply_transformed(&mut machine, &tickets_request, raw_result, &db.store).await;
        if attempt == 0 {
            assert_eq!(machine.next_stage(), Some(StageName::Tickets));
        }
    }
    assert!(machine.next_stage().is_none());
    let envelope = machine.finish().expect("terminal envelope");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
    assert_eq!(
        envelope.outcome.escalation.as_ref().unwrap().gate,
        GATE_D_MACHINE_GATE
    );
    orchestration::decomposition::validate_terminal_decomposition_envelope(&envelope)
        .expect("declared validation accepts the repeated-failure topology");
    db.teardown().await;
}

/// Drives the production boundary up to and including the first Gate-D
/// failure: the four pre-Gate-D stages, then a real tickets emission whose
/// persisted tree member is deleted through the authorized fault-injection
/// path, so the shared transformer records a genuine Gate-D failure and the
/// machine requests its one authorized retry (the shared prefix of both
/// MAMBO-3-65 §2.1 mixed histories).
async fn drive_to_gate_d_retry(
    db: &DisposableStore,
    gateway: &mut ScriptedGateway,
    fixture: &Fixture,
    request_ref: &RequestReference,
) -> DecompositionMachine {
    let prd_ref = db
        .store
        .put(
            ratified_prd().as_bytes(),
            "text/markdown",
            artifact_store::Provenance::Factory,
        )
        .await
        .expect("ratified PRD persists");
    let commit_sha = fixture.git_commit_fixture();
    let request = fixture.gate_d_request(&prd_ref, &format!("fixture/repo@{commit_sha}"));
    let runtime = fixture.runtime();
    let mut machine = DecompositionMachine::new(request, &runtime).expect("machine");
    for _ in 0..4 {
        let (_, result) = drive_raw(&mut machine, gateway, request_ref, &db.store).await;
        machine
            .apply_response(DecompositionStageExecutionResponse::Completed(Box::new(
                result,
            )))
            .expect("applies");
    }
    let (tickets_request, raw_result) =
        drive_raw(&mut machine, gateway, request_ref, &db.store).await;
    let tree_ref = raw_result
        .artifacts
        .get(DECOMPOSITION_TREE_ARTIFACT)
        .cloned()
        .expect("tree index artifact");
    let index: DecompositionTreeIndex =
        serde_json::from_slice(&db.get(&tree_ref).await.content).expect("typed tree index");
    let (_, victim_digest) = index
        .files
        .iter()
        .find(|(path, _)| path.starts_with("tickets/"))
        .expect("at least one ticket member");
    let deleted = db
        .fault_inject("DELETE FROM artifacts WHERE digest = $1", victim_digest)
        .await;
    assert_eq!(deleted, 1);
    let first_failure = apply_transformed(&mut machine, &tickets_request, raw_result, &db.store)
        .await
        .record;
    assert!(
        first_failure
            .defects
            .as_deref()
            .is_some_and(|defects| !defects.is_empty()),
        "the deleted member surfaces as a gate-d failure"
    );
    assert_eq!(
        machine.next_stage(),
        Some(StageName::Tickets),
        "the one authorized retry re-requests tickets"
    );
    machine
}

/// Appends the terminal envelope through the production evidence chain and
/// reads the stored record back, so every assertion below is made against
/// the durably recorded evidence rather than the in-memory envelope.
async fn append_and_read_back(
    db: &DisposableStore,
    envelope: &EvidenceEnvelope,
) -> EvidenceEnvelope {
    let bytes = serde_json::to_vec(envelope).expect("envelope serializes");
    let store = EvidenceStore::new(db.writer.clone());
    store
        .append(&bytes)
        .await
        .expect("terminal evidence appends");
    let records = store
        .get_by_request_id(&envelope.request_id.to_string())
        .await
        .expect("the chain is readable");
    let record = records.last().expect("the terminal record is on the chain");
    serde_json::from_slice(&record.envelope).expect("the stored record is a typed envelope")
}

/// MAMBO-3-65 AC1 (`⟨fail, exhausted⟩` row): a Gate-D failure whose retry
/// self-lint-exhausts no longer errors the workflow out. The run terminates
/// `Escalated` at `decomposition-lint` and that terminal is durably
/// recorded on the production evidence chain, both tickets records intact.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn gate_d_failure_then_exhausted_retry_records_its_escalation_on_the_chain() {
    let db = DisposableStore::create().await;
    let fixture = Fixture::new();
    let program_id = uuid::Uuid::parse_str(PROGRAM_ID).expect("fixed program id");
    let request_id = RequestId::from_bytes(*program_id.as_bytes()).expect("program id is UUIDv7");
    let request_ref = RequestReference::new(request_id, None);
    let mut gateway = Fixture::gateway(&[
        architecture_output(),
        verdict("GO"),
        ok(conforming_tree_output()),
        // The retry emits only lint-hostile trees, so the bounded in-stage
        // self-lint loop exhausts instead of reaching Gate D at all.
        ok(hostile_tree_output()),
        ok(hostile_tree_output()),
        ok(hostile_tree_output()),
    ]);
    let mut machine = drive_to_gate_d_retry(&db, &mut gateway, &fixture, &request_ref).await;

    let (retry_request, retry_result) =
        drive_raw(&mut machine, &mut gateway, &request_ref, &db.store).await;
    assert!(
        retry_result.self_lint_exhaustion.is_some(),
        "the retry exhausts its bounded self-lint loop"
    );
    apply_transformed(&mut machine, &retry_request, retry_result, &db.store).await;
    assert!(machine.next_stage().is_none());

    let envelope = machine
        .finish()
        .expect("the mixed ⟨fail, exhausted⟩ terminal is recorded, not refused");
    let recorded = append_and_read_back(&db, &envelope).await;
    assert_eq!(recorded.outcome.status, OutcomeStatus::Escalated);
    let escalation = recorded.outcome.escalation.as_ref().expect("escalation");
    assert_eq!(escalation.gate, DECOMPOSITION_LINT_GATE);
    assert!(
        escalation
            .defects
            .iter()
            .any(|defect| defect.contains("TKT")),
        "the surviving self-lint violations reach the recorded escalation: {:?}",
        escalation.defects
    );
    let tickets: Vec<_> = recorded
        .stages
        .iter()
        .filter(|stage| stage.name == StageName::Tickets)
        .collect();
    assert_eq!(tickets.len(), 2, "both tickets records are on the chain");
    assert_eq!(
        tickets[1].artifacts.as_deref().map(<[String]>::len),
        Some(0),
        "nothing refusable reaches the exhausted retry's artifact record"
    );
    db.teardown().await;
}

/// MAMBO-3-65 AC1 (`⟨fail, failed⟩` row): a Gate-D failure whose retry
/// fails at the transport level — the exact branch `run_decomposition_local`
/// takes on a stage-execution error — terminates `Abandoned` with its
/// terminal durably recorded on the production evidence chain.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn gate_d_failure_then_failed_retry_records_its_abandonment_on_the_chain() {
    let db = DisposableStore::create().await;
    let fixture = Fixture::new();
    let program_id = uuid::Uuid::parse_str(PROGRAM_ID).expect("fixed program id");
    let request_id = RequestId::from_bytes(*program_id.as_bytes()).expect("program id is UUIDv7");
    let request_ref = RequestReference::new(request_id, None);
    let mut gateway = Fixture::gateway(&[
        architecture_output(),
        verdict("GO"),
        ok(conforming_tree_output()),
        Err(InvocationFailure::Tooling(
            "provider unavailable".to_owned(),
        )),
    ]);
    let mut machine = drive_to_gate_d_retry(&db, &mut gateway, &fixture, &request_ref).await;

    // The driver's failure branch, verbatim: the retry stage errors before
    // any record exists, so the failed-stage record is synthesized from the
    // request and applied as a Failed response.
    let retry_request = machine.stage_request().expect("the retry is requested");
    let error = execute_decomposition_stage(
        retry_request.clone(),
        &mut gateway,
        None,
        None,
        &request_ref,
        &db.store,
    )
    .await
    .expect_err("the scripted transport failure surfaces");
    let failed =
        decomposition_failed_stage(&retry_request, error.to_string(), gateway.take_accounting())
            .expect("failed-stage record");
    let detail = failed.detail.clone();
    machine
        .apply_response(DecompositionStageExecutionResponse::Failed(failed))
        .expect("the failed retry applies");
    assert!(machine.next_stage().is_none());

    let envelope = machine
        .finish()
        .expect("the mixed ⟨fail, failed⟩ terminal is recorded, not refused");
    let recorded = append_and_read_back(&db, &envelope).await;
    assert_eq!(recorded.outcome.status, OutcomeStatus::Abandoned);
    assert_eq!(
        recorded.outcome.measures.as_deref().expect("measures"),
        [detail]
    );
    let tickets: Vec<_> = recorded
        .stages
        .iter()
        .filter(|stage| stage.name == StageName::Tickets)
        .collect();
    assert_eq!(tickets.len(), 2, "both tickets records are on the chain");
    assert_eq!(
        tickets[1].artifacts.as_deref().map(<[String]>::len),
        Some(0),
        "a failed retry records no artifacts"
    );
    db.teardown().await;
}

/// Regression guardrail: the Gate-D read of the pinned tree index is not
/// an unchecked CAS read. The store recomputes the content digest on every
/// read (`crates/artifact-store`, `artifact_from_row`), so mutating the
/// STORED tree-index bytes after emission — the row's digest key left
/// untouched — surfaces through the production loader as a tree-index
/// corruption finding and the shared transformer fails closed into the
/// first Gate-D failure instead of decoding tampered index bytes.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn gate_d_transformer_fails_closed_on_mutated_stored_index_bytes() {
    let db = DisposableStore::create().await;
    let fixture = Fixture::new();
    let commit_sha = fixture.git_commit_fixture();
    let prd_ref = db
        .store
        .put(
            ratified_prd().as_bytes(),
            "text/markdown",
            artifact_store::Provenance::Factory,
        )
        .await
        .expect("ratified PRD persists");
    let request = fixture.gate_d_request(&prd_ref, &format!("fixture/repo@{commit_sha}"));
    let runtime = fixture.runtime();
    let mut machine = DecompositionMachine::new(request, &runtime).expect("machine");
    let program_id = uuid::Uuid::parse_str(PROGRAM_ID).expect("fixed program id");
    let request_id = RequestId::from_bytes(*program_id.as_bytes()).expect("program id is UUIDv7");
    let request_ref = RequestReference::new(request_id, None);
    let mut gateway = Fixture::gateway(&[
        architecture_output(),
        verdict("GO"),
        ok(conforming_tree_output()),
    ]);
    for _ in 0..4 {
        let (_, result) = drive_raw(&mut machine, &mut gateway, &request_ref, &db.store).await;
        machine
            .apply_response(DecompositionStageExecutionResponse::Completed(Box::new(
                result,
            )))
            .expect("applies");
    }
    let (tickets_request, raw_result) =
        drive_raw(&mut machine, &mut gateway, &request_ref, &db.store).await;
    let tree_ref = raw_result
        .artifacts
        .get(DECOMPOSITION_TREE_ARTIFACT)
        .cloned()
        .expect("tree index artifact");
    // Mutate the stored index bytes in place (append one space byte): the
    // row's content no longer hashes to its own digest key, which only the
    // store's read-time digest recomputation can notice.
    let mutated = db
        .fault_inject(
            "UPDATE artifacts SET content = content || '\\x20'::bytea WHERE digest = $1",
            &tree_ref,
        )
        .await;
    assert_eq!(mutated, 1);
    let first_failure =
        apply_transformed(&mut machine, &tickets_request, raw_result, &db.store).await;
    let defects = first_failure
        .record
        .defects
        .as_deref()
        .expect("mutated stored index bytes must fail closed");
    assert!(
        defects
            .iter()
            .any(|d| d.contains(DECOMPOSITION_TREE_ARTIFACT) && d.contains("corruption")),
        "the tree-index corruption finding names the artifact: {defects:?}"
    );
    assert_eq!(
        machine.next_stage(),
        Some(StageName::Tickets),
        "a tampered index fails closed into the one authorized retry"
    );
    db.teardown().await;
}

/// AC1/AC6 (index-binding case): a clean decomposition pass parks at
/// `awaiting-ratification` — in the same test, the Gate-D-produced
/// terminal `Pending` envelope (its validated decomposition-tree.v1 index
/// digest recorded first in the terminal tickets-stage record's artifact
/// list) is appended through the production evidence chain and the run's
/// queue is derived by the real `runs` queue-derivation surface, reached
/// through the `mambo runs show --json` binary because ticket §5 permits
/// no `runs` dependency for `orchestration`.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn passing_decomposition_derives_awaiting_ratification_through_runs_queue() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            0.0,
            &[
                architecture_output(),
                verdict("GO"),
                ok(conforming_tree_output()),
            ],
        )
        .await
        .expect("workflow");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    let tickets_stage = envelope.stages.last().expect("tickets stage");
    assert_eq!(tickets_stage.name, StageName::Tickets);
    let tree_ref = tickets_stage
        .artifacts
        .as_deref()
        .and_then(|refs| refs.first())
        .expect("the validated tree-index digest is recorded first");
    let index: DecompositionTreeIndex =
        serde_json::from_slice(&db.get(tree_ref).await.content).expect("typed tree index");
    assert_eq!(index.schema_version, DECOMPOSITION_TREE_SCHEMA_VERSION);
    let bytes = serde_json::to_vec(&envelope).expect("envelope serializes");
    EvidenceStore::new(db.writer.clone())
        .append(&bytes)
        .await
        .expect("terminal evidence appends");
    let request_id = envelope.request_id.to_string();
    let output = mambo(&["runs", "show", &request_id, "--json"], &db.writer_url);
    assert!(
        output.status.success(),
        "mambo runs show failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let detail: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("runs show emits JSON");
    assert_eq!(
        detail["summary"]["queue"], "awaiting-ratification",
        "a lone unconsumed terminal Pending record derives awaiting-ratification: {detail}"
    );
    db.teardown().await;
}

/// MAMBO-3-47 AC3 (machine side): a rework run whose request carries the
/// operator's Gate-D rejection note surfaces that note verbatim in the
/// tickets-stage model input — and only there; architect and critique
/// prompts never see it.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn rework_run_carries_the_rejection_note_into_the_tickets_stage_input() {
    let db = DisposableStore::create().await;
    let note = "Split MAMBO-785-002 into schema and wiring tickets.";
    let (envelope, prompts) = Fixture::new()
        .run_with_rejection_note(
            &db.store,
            note,
            &[
                architecture_output(),
                verdict("GO"),
                ok(conforming_tree_output()),
            ],
        )
        .await;
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    assert_eq!(prompts.len(), 3, "architect, critique, tickets prompts");
    let tickets_prompt = prompts.last().expect("tickets prompt");
    assert!(
        tickets_prompt.contains("OPERATOR REJECTION NOTE"),
        "the tickets prompt names the operator rejection block"
    );
    assert!(
        tickets_prompt.contains(note),
        "the tickets prompt carries the note verbatim"
    );
    for prompt in &prompts[..prompts.len() - 1] {
        assert!(
            !prompt.contains(note),
            "the note is tickets-stage input only"
        );
    }
    db.teardown().await;
}

/// Live seam: `run_decomposition_local` applies the shared transformer
/// before a successful Tickets response ever reaches
/// `DecompositionMachine::apply` — proven end to end against the real
/// store with a clean fixture (no fault injection): the run reaches
/// `Pending` with the tree-index digest first and no violation key.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn local_driver_applies_the_shared_transformer_before_machine_application() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            0.0,
            &[
                architecture_output(),
                verdict("GO"),
                ok(conforming_tree_output()),
            ],
        )
        .await
        .expect("workflow");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    let tickets_stage = envelope.stages.last().expect("tickets stage");
    let tree_ref = tickets_stage
        .artifacts
        .as_deref()
        .and_then(|refs| refs.first())
        .expect("tree index reference recorded first");
    let index: DecompositionTreeIndex =
        serde_json::from_slice(&db.get(tree_ref).await.content).expect("typed tree index");
    assert_eq!(index.schema_version, DECOMPOSITION_TREE_SCHEMA_VERSION);
    db.teardown().await;
}

/// MAMBO-3-66 AC5 + AC1 (end to end): when the ratified PRD names
/// invariants, the stamping directive and every declared id reach the
/// tickets stage's model prompt — the MAMBO-3-47 note-propagation
/// precedent — and a stamped, fully covering emission passes the machine
/// half of Gate D against the live store (terminal `Pending`, no defects,
/// no violation artifact).
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn stamped_decomposition_carries_the_directive_and_passes_gate_d() {
    let db = DisposableStore::create().await;
    let (envelope, prompts) = Fixture::new()
        .run_with_prd(
            &db.store,
            &ratified_prd_with_invariants(),
            &[
                architecture_output(),
                verdict("GO"),
                ok(stamped_tree_output()),
            ],
        )
        .await;
    let tickets_prompt = prompts.last().expect("tickets prompt");
    for needle in [
        "INVARIANT STAMPING",
        "`Invariants:`",
        "- INV-<N>",
        "INV-1: The fixture widget is never created twice for one request.",
        "INV-2: The fixture widget never leaves the queue without an outcome.",
    ] {
        assert!(
            tickets_prompt.contains(needle),
            "the tickets prompt must carry {needle:?}:\n{tickets_prompt}"
        );
    }
    for prompt in &prompts[..prompts.len() - 1] {
        assert!(
            !prompt.contains("INVARIANT STAMPING"),
            "the stamping directive is tickets-stage input only"
        );
    }
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    let tickets_stage = envelope.stages.last().expect("tickets stage");
    assert_eq!(tickets_stage.name, StageName::Tickets);
    assert!(
        tickets_stage
            .defects
            .as_deref()
            .unwrap_or_default()
            .is_empty(),
        "a fully covering stamped emission carries no Gate D defect: {:?}",
        tickets_stage.defects
    );
    db.teardown().await;
}

/// MAMBO-3-63 AC3 + AC7 (end to end): a `formal: required` component
/// whose spec holds is machine-checked between architecture acceptance
/// and decomposition dispatch. The run proceeds to tickets, and the
/// critique stage the step gated records the design-verify report — whose
/// per-component transcript digest resolves in CAS to the verbatim
/// checker transcript the verdict rests on.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn design_verify_pass_pins_the_transcript_digest_and_dispatches_decomposition() {
    let db = DisposableStore::create().await;
    let mut checker = ScriptedChecker::holding();
    let (envelope, _) = Fixture::new()
        .run_with_checker(
            &db.store,
            &ratified_prd_with_invariants(),
            &[
                architecture_output_requiring_formal(),
                verdict("GO"),
                ok(stamped_tree_output()),
            ],
            &mut checker,
        )
        .await;
    assert_eq!(
        checker.seen,
        ["widget:Widget"],
        "the declared spec is checked"
    );
    assert_eq!(
        sequence(&envelope),
        [
            StageName::IntakeClassify,
            StageName::ContextSnapshot,
            StageName::Architect,
            StageName::Critique,
            StageName::Tickets,
        ],
        "a holding design dispatches decomposition"
    );
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    let critique = envelope
        .stages
        .iter()
        .find(|stage| stage.name == StageName::Critique)
        .expect("critique stage");
    assert_eq!(critique.verdict, StageVerdict::Go);
    let mut report = None;
    for reference in critique.artifacts.iter().flatten() {
        if let Ok(parsed) =
            serde_json::from_slice::<serde_json::Value>(&db.get(reference).await.content)
            && parsed["schema_version"] == "design-verify-report.v1"
        {
            report = Some(parsed);
        }
    }
    let report = report.expect("the gated critique stage records the design-verify report");
    assert_eq!(report["status"], "passed");
    assert_eq!(report["components"][0]["name"], "widget");
    assert_eq!(report["components"][0]["status"], "checked");
    assert_eq!(report["components"][0]["invariants"][0], "INV-1");
    assert_eq!(report["components"][0]["properties"][0], "NeverTwice");
    let transcript_digest = report["components"][0]["transcript_digest"]
        .as_str()
        .expect("a checked component pins its transcript digest");
    assert!(
        critique
            .artifacts
            .iter()
            .flatten()
            .any(|reference| reference == transcript_digest),
        "the transcript digest is recorded on the chain: {:?}",
        critique.artifacts
    );
    assert_eq!(
        String::from_utf8(db.get(transcript_digest).await.content).expect("utf-8 transcript"),
        "Model checking completed. No error has been found.\n",
        "the pinned digest resolves to the verbatim checker transcript"
    );
    db.teardown().await;
}

/// MAMBO-3-63 AC2 (end to end): a refuted design holds the accepted
/// architecture, threads the verbatim counterexample into the
/// architecture revise prompt — and only there — and the re-verified
/// revision then dispatches decomposition. No ticket is ever written
/// behind the refuted design.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn a_refuted_design_threads_its_counterexample_into_the_revise_prompt_only() {
    let db = DisposableStore::create().await;
    let trace = "Error: Invariant NeverTwice is violated.\nState 1: made = 2\n";
    let mut checker = ScriptedChecker::new(vec![
        Ok(CheckerOutcome {
            holds: false,
            transcript: trace.to_owned(),
        }),
        Ok(CheckerOutcome {
            holds: true,
            transcript: "Model checking completed. No error has been found.\n".to_owned(),
        }),
    ]);
    let (envelope, prompts) = Fixture::new()
        .run_with_checker(
            &db.store,
            &ratified_prd_with_invariants(),
            &[
                architecture_output_requiring_formal(),
                verdict("GO"),
                architecture_output_requiring_formal(),
                verdict("GO"),
                ok(stamped_tree_output()),
            ],
            &mut checker,
        )
        .await;
    assert_eq!(
        sequence(&envelope),
        [
            StageName::IntakeClassify,
            StageName::ContextSnapshot,
            StageName::Architect,
            StageName::Critique,
            StageName::Revise,
            StageName::Critique,
            StageName::Tickets,
        ],
        "a refuted design routes through the architecture revise loop"
    );
    let refused = envelope
        .stages
        .iter()
        .find(|stage| stage.name == StageName::Critique)
        .expect("the gated critique stage");
    assert_eq!(refused.verdict, StageVerdict::Hold);
    assert!(
        refused
            .defects
            .iter()
            .flatten()
            .any(|defect| defect.starts_with("design-verify: DV009:")),
        "the hold names the step that refused: {:?}",
        refused.defects
    );
    let carrying: Vec<usize> = prompts
        .iter()
        .enumerate()
        .filter(|(_, prompt)| prompt.contains(trace))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(
        carrying.len(),
        1,
        "the counterexample reaches exactly one prompt: {carrying:?}"
    );
    let revise_prompt = &prompts[carrying[0]];
    assert!(
        revise_prompt.contains("COUNTEREXAMPLE TRACE"),
        "{revise_prompt}"
    );
    assert!(
        revise_prompt.contains("DESIGN VERIFY (design-verify) REFUSED"),
        "{revise_prompt}"
    );
    assert!(
        !prompts.last().expect("tickets prompt").contains(trace),
        "the trace never travels on to decomposition"
    );
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    db.teardown().await;
}

/// MAMBO-3-63 AC4 (end to end): an architecture whose every component
/// declares `formal: none` spends no checker run and records the explicit
/// skip, with each component's stated justification, as the step's
/// outcome on the chain.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn an_all_skipped_architecture_records_its_justified_skip() {
    let db = DisposableStore::create().await;
    // Scripted with no outcomes at all: any checker call panics.
    let mut checker = ScriptedChecker::new(Vec::new());
    let (envelope, _) = Fixture::new()
        .run_with_checker(
            &db.store,
            &ratified_prd_with_invariants(),
            &[
                architecture_output(),
                verdict("GO"),
                ok(stamped_tree_output()),
            ],
            &mut checker,
        )
        .await;
    assert!(checker.seen.is_empty(), "no component triggers the checker");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    let critique = envelope
        .stages
        .iter()
        .find(|stage| stage.name == StageName::Critique)
        .expect("critique stage");
    let mut report = None;
    for reference in critique.artifacts.iter().flatten() {
        if let Ok(parsed) =
            serde_json::from_slice::<serde_json::Value>(&db.get(reference).await.content)
            && parsed["schema_version"] == "design-verify-report.v1"
        {
            report = Some(parsed);
        }
    }
    let report = report.expect("an all-skipped run still records its report");
    assert_eq!(report["status"], "skipped");
    assert_eq!(report["components"][0]["status"], "skipped");
    assert_eq!(report["components"][0]["formal"], "none");
    assert!(
        report["components"][0]["justification"]
            .as_str()
            .expect("a skip states its justification")
            .contains("holds no durable, concurrent or multi-writer state")
    );
    assert!(
        report["components"][0]["transcript_digest"].is_null(),
        "a skip pins no transcript"
    );
    db.teardown().await;
}
