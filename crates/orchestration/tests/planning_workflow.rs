use artifact_store::{Artifact, ArtifactStore, digest};
use contracts::{
    Accounting, EvidenceEnvelope, ExceptionKind, ModelInvocation, OutcomeStatus, RequestEnvelope,
    RiskTier, StageName, StageVerdict,
};
use orchestration::workflow::{PlanningRequest, TrustedRuntimeConfig, run_local};
use serde_json::json;
use sqlx::{PgPool, postgres::PgConnectOptions};
use stage_runner::{GatewayReply, InvocationFailure, testing::ScriptedGateway};
use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;

fn run_git<const N: usize>(path: &Path, args: [&str; N]) {
    let output = std::process::Command::new("git")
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
            "salsa_planning_test_{}_{}_{}",
            std::process::id(),
            suffix,
            ordinal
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
        maintenance.close().await;
        let migrator = PgPool::connect_with(isolated_options(
            "SALSA_TEST_MIGRATE_DATABASE_URL",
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
            "SALSA_TEST_WRITER_DATABASE_URL",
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
            "SALSA_TEST_ADMIN_DATABASE_URL",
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
        // The pinned checkout must be a real git clone pinned at a real
        // commit: the context-snapshot stage aligns it to the request's
        // pinned sha before reading (gap #59).
        run_git(&repo, ["init", "-q"]);
        run_git(&repo, ["config", "user.name", "Planning Fixture"]);
        run_git(
            &repo,
            ["config", "user.email", "planning-fixture@example.invalid"],
        );
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-qm", "fixture"]);
        let output = std::process::Command::new("git")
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
        self.request_with_budget(20.0)
    }
    fn request_with_budget(&self, cost_usd: f64) -> PlanningRequest {
        let request: RequestEnvelope = serde_json::from_value(json!({
            "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-000000000111",
            "created_at":"2026-11-17T12:00:00Z", "type":"plan", "requester":{"principal":"operator","kind":"human"},
            "purpose":"Plan fixture", "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],
            "outcome":"Planning package", "risk":{"tier":"T0","reversibility":"reversible"},
            "authority":{"max_credential_ttl_seconds":300}, "budgets":{"wall_time_seconds":3600,"cost_usd":cost_usd},
            "execution_profile":{"plane_requirements":["linux-container"]}, "rollout_profile":"plan-only"
        })).expect("typed request");
        PlanningRequest {
            request,
            target_refs: vec![format!("fixture/repo@{}", self.pinned_sha)],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
        }
    }
    fn runtime(&self) -> TrustedRuntimeConfig {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        TrustedRuntimeConfig {
            checkout_root: self.checkouts.path().to_path_buf(),
            repository_root: root.clone(),
            contract_root: root.join("contracts/stages"),
            // run_local receives the store directly; the URL field is only
            // consumed by the serving entry point.
            artifact_database_url: std::env::var("SALSA_TEST_WRITER_DATABASE_URL")
                .unwrap_or_default(),
        }
    }
    fn gateway(outputs: &[Result<&str, InvocationFailure>]) -> ScriptedGateway {
        let mut invocations = Vec::new();
        let responses = outputs
            .iter()
            .enumerate()
            .map(|(index, output)| match output {
                Ok(output) => {
                    invocations.push(invocation(index));
                    Ok(GatewayReply {
                        output: (*output).to_owned(),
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
        outputs: &[Result<&str, InvocationFailure>],
    ) -> Result<EvidenceEnvelope, orchestration::workflow::PlanningError> {
        run_local(
            self.request(),
            &self.runtime(),
            &mut Self::gateway(outputs),
            None,
            store,
        )
        .await
    }
    async fn run_with_budget(
        &self,
        store: &ArtifactStore,
        outputs: &[Result<&str, InvocationFailure>],
        cost_usd: f64,
    ) -> Result<EvidenceEnvelope, orchestration::workflow::PlanningError> {
        run_local(
            self.request_with_budget(cost_usd),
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
fn ok(output: &'static str) -> Result<&'static str, InvocationFailure> {
    Ok(output)
}
fn sequence(envelope: &EvidenceEnvelope) -> Vec<StageName> {
    envelope.stages.iter().map(|s| s.name).collect()
}
fn assert_topology(envelope: &EvidenceEnvelope) {
    for (index, stage) in envelope.stages.iter().enumerate() {
        if stage.name == StageName::Architect {
            assert_eq!(
                (
                    envelope.stages[index - 1].name,
                    envelope.stages[index - 1].verdict
                ),
                (StageName::Product, StageVerdict::Go)
            );
        }
        if stage.name == StageName::HappyGate {
            assert_eq!(
                (
                    envelope.stages[index - 1].name,
                    envelope.stages[index - 1].verdict
                ),
                (StageName::Critique, StageVerdict::Go)
            );
        }
        if stage.name == StageName::Tickets {
            assert_eq!(
                (
                    envelope.stages[index - 1].name,
                    envelope.stages[index - 1].verdict
                ),
                (StageName::HappyGate, StageVerdict::Go)
            );
        }
        if stage.name == StageName::Revise {
            assert_eq!(envelope.stages[index + 1].name, StageName::Critique);
        }
    }
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn happy_path_classifies_accounts_and_persists_every_artifact() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
            ],
        )
        .await
        .expect("workflow");
    assert_eq!(envelope.policy.risk_tier, RiskTier::T2);
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    assert!(!sequence(&envelope).contains(&StageName::Revise));
    assert!((envelope.economics.model_cost_usd - 0.5).abs() < f64::EPSILON);
    assert!((envelope.economics.budget_utilization - 0.025).abs() < f64::EPSILON);
    let context_sources = envelope
        .provenance
        .context_sources
        .as_ref()
        .expect("context sources recorded");
    assert_eq!(context_sources.len(), 2);
    let snapshot_artifacts = envelope
        .stages
        .iter()
        .find(|stage| stage.name == StageName::ContextSnapshot)
        .and_then(|stage| stage.artifacts.as_ref())
        .expect("snapshot artifacts recorded");
    assert_eq!(context_sources, snapshot_artifacts);
    assert_topology(&envelope);

    // Every recorded stage artifact reference resolves to verified bytes.
    for stage in &envelope.stages {
        for reference in stage.artifacts.iter().flatten() {
            let artifact = db.get(reference).await;
            assert_eq!(digest(&artifact.content), *reference);
        }
    }
    // Byte-for-byte round trip of a known artifact: the risk tier is stored
    // as its JSON serialization with an application/json media type.
    let risk = db.get(&digest(b"\"T2\"")).await;
    assert_eq!(risk.content, b"\"T2\"");
    assert_eq!(risk.media_type, "application/json");
    // Snapshot outputs are plain text; the architect plan is markdown.
    for reference in snapshot_artifacts {
        assert_eq!(db.get(reference).await.media_type, "text/plain");
    }
    let architect_ref = envelope
        .stages
        .iter()
        .find(|stage| stage.name == StageName::Architect)
        .and_then(|stage| stage.artifacts.as_ref())
        .and_then(|artifacts| artifacts.first())
        .expect("architect artifact recorded");
    assert_eq!(db.get(architect_ref).await.media_type, "text/markdown");
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn overshooting_spend_records_budget_overshoot_exception() {
    let db = DisposableStore::create().await;
    // Five metered invocations at $0.10 against a $0.30 budget: the final
    // call lands past the admission line, so utilization exceeds 1.0 and the
    // terminal envelope must carry the budget-overshoot exception — and still
    // validate instead of losing the evidence record.
    let envelope = Fixture::new()
        .run_with_budget(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
            ],
            0.30,
        )
        .await
        .expect("overshooting workflow still produces a valid envelope");
    assert!((envelope.economics.model_cost_usd - 0.5).abs() < f64::EPSILON);
    assert!(envelope.economics.budget_utilization > 1.0);
    assert!(envelope.economics.budget_utilization <= 2.0);
    let exceptions = envelope
        .policy
        .exceptions
        .as_ref()
        .expect("overshoot exception recorded");
    assert_eq!(exceptions.len(), 1);
    assert_eq!(exceptions[0].kind, ExceptionKind::BudgetOvershoot);
    assert_eq!(
        exceptions[0].detail,
        "model spend $0.50 exceeded budget $0.30 (utilization 1.6667); \
         final call completed past the admission check"
    );
    // The exception legalizes the envelope without masking the outcome.
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn critique_hold_hold_go_recritiques_every_revision() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: first"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: second"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
            ],
        )
        .await
        .expect("workflow");
    let names: Vec<_> = sequence(&envelope)
        .into_iter()
        .filter(|n| {
            matches!(
                n,
                StageName::Critique | StageName::Revise | StageName::HappyGate
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            StageName::Critique,
            StageName::Revise,
            StageName::Critique,
            StageName::Revise,
            StageName::Critique,
            StageName::HappyGate
        ]
    );
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn happy_hold_reenters_through_revise_and_critique() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```\nDEFECT: residual"),
                ok("```verdict\nHOLD\n```\nDEFECT: concern"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```\nDEFECT: residual"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
            ],
        )
        .await
        .expect("workflow");
    let names = sequence(&envelope);
    let first = names
        .iter()
        .position(|n| *n == StageName::HappyGate)
        .unwrap();
    assert_eq!(
        &names[first..first + 4],
        [
            StageName::HappyGate,
            StageName::Revise,
            StageName::Critique,
            StageName::HappyGate
        ]
    );
    assert_topology(&envelope);
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn snapshot_seeds_first_review_sentinels_and_revise_stores_plan_diff() {
    let db = DisposableStore::create().await;
    let fixture = Fixture::new();
    fixture
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: first"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
            ],
        )
        .await
        .expect("workflow");
    // The scripted outputs make every intermediate artifact's bytes
    // deterministic, so presence is asserted by computed content address.
    let expected: [(&str, String); 5] = [
        (
            "first-review findings sentinel",
            "FIRST REVIEW: no prior gate findings exist for this plan. Perform a full review."
                .to_owned(),
        ),
        (
            "first-review diff sentinel",
            "FIRST REVIEW: no revision has occurred; the entire plan is new.".to_owned(),
        ),
        (
            // The revise output equals the architect plan, so the stored
            // revision diff is the deterministic no-change marker.
            "revision diff",
            "REVISION PRODUCED NO TEXTUAL CHANGES.".to_owned(),
        ),
        (
            // Findings are header-wrapped so their bytes never collide with
            // the verbatim evaluator artifact inside a single invocation.
            "critique findings",
            "GATE FINDINGS from the critique stage (verbatim evaluator output follows):\n\n\
             ```verdict\nHOLD\n```\nDEFECT: first"
                .to_owned(),
        ),
        (
            "happy-gate findings",
            "GATE FINDINGS from the happy-gate stage (verbatim evaluator output follows):\n\n\
             ```verdict\nGO\n```"
                .to_owned(),
        ),
    ];
    for (what, content) in expected {
        let artifact = db.get(&digest(content.as_bytes())).await;
        assert_eq!(artifact.content, content.as_bytes(), "{what} bytes");
        assert_eq!(artifact.media_type, "text/plain", "{what} media type");
    }
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn both_gate_exhaustions_preserve_the_exhausting_gates_own_defects() {
    let db = DisposableStore::create().await;
    let critique = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: first"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: second"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: third"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: final critique"),
            ],
        )
        .await
        .expect("critique exhaustion");
    assert_eq!(
        critique.outcome.escalation.as_ref().unwrap().defects,
        ["final critique"]
    );
    // SALSA-2-18: the happy-gate escalation carries the gate's own named
    // defects from its final hold — never the (residual) critique GO defects.
    let happy = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```\nDEFECT: one"),
                ok("```verdict\nHOLD\n```\nDEFECT: gate first"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```\nDEFECT: two"),
                ok("```verdict\nHOLD\n```\nDEFECT: gate second"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```\nDEFECT: final verbatim"),
                ok("```verdict\nHOLD\n```\nDEFECT: final gate defect"),
            ],
        )
        .await
        .expect("happy exhaustion");
    let escalation = happy.outcome.escalation.as_ref().unwrap();
    assert_eq!(
        (escalation.gate.as_str(), escalation.iterations),
        ("happy-gate", 3)
    );
    assert_eq!(escalation.defects, ["final gate defect"]);
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn happy_exhaustion_without_critique_defects_persists_synthesized_escalation() {
    // SALSA-2-12 N5: defect-less gate exhaustion is the case that most needs
    // evidence; it must yield a schema-valid escalated envelope carrying the
    // canonical synthesized defect entry instead of a bare PlanningError.
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nHOLD\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nHOLD\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nGO\n```"),
                ok("```verdict\nHOLD\n```"),
            ],
        )
        .await
        .expect("defect-less exhaustion still produces a valid escalated envelope");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
    let escalation = envelope.outcome.escalation.as_ref().unwrap();
    assert_eq!(
        (escalation.gate.as_str(), escalation.iterations),
        ("happy-gate", 3)
    );
    assert_eq!(
        escalation.defects,
        ["exhaustion-without-named-defects: happy-gate exhausted after 3 iterations"]
    );
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn product_hold_terminates_as_a_clarification_escalation() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            &[ok("The ticket names no users and no success criteria.\n\
                 DEFECT: Who consumes the exported data, and through which surface?\n\
                 DEFECT: What makes this ticket done: which test or file proves it?\n\
                 ```verdict\nHOLD\n```")],
        )
        .await
        .expect("clarification bounce still produces a valid envelope");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
    assert_eq!(
        sequence(&envelope),
        [
            StageName::IntakeClassify,
            StageName::ContextSnapshot,
            StageName::Product
        ]
    );
    let escalation = envelope.outcome.escalation.as_ref().unwrap();
    assert_eq!(
        (escalation.gate.as_str(), escalation.iterations),
        ("product-clarification", 1)
    );
    assert_eq!(
        escalation.defects,
        [
            "Who consumes the exported data, and through which surface?",
            "What makes this ticket done: which test or file proves it?"
        ]
    );
    db.teardown().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn nonretryable_stage_failure_creates_valid_abandoned_shape() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                Err(InvocationFailure::Tooling(
                    "provider unavailable".to_owned(),
                )),
            ],
        )
        .await
        .expect("abandoned envelope");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Abandoned);
    assert_eq!(
        sequence(&envelope),
        [
            StageName::IntakeClassify,
            StageName::ContextSnapshot,
            StageName::Product,
            StageName::Architect,
            StageName::Critique
        ]
    );
    assert!(envelope.outcome.measures.as_ref().unwrap()[0].contains("provider unavailable"));

    let revise_failure = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: revise"),
                Err(InvocationFailure::Tooling("revision failed".to_owned())),
            ],
        )
        .await
        .expect("failed revise still validates");
    assert_eq!(revise_failure.outcome.status, OutcomeStatus::Abandoned);
    assert_eq!(
        revise_failure.stages.last().unwrap().name,
        StageName::Revise
    );
    db.teardown().await;
}

/// The removed filesystem artifact root must never resurface in sources or
/// the harness scripts. The needle is assembled at run time so this test's
/// own source cannot match itself.
#[test]
fn removed_artifact_root_variable_is_absent_from_sources_and_scripts() {
    let needle = format!("SALSA_ARTIFACT_{}", "ROOT");
    let crates_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    scan(&crates_root, &needle, &mut offenders);
    assert!(
        offenders.is_empty(),
        "{needle} still referenced by: {offenders:?}"
    );
}
fn scan(path: &Path, needle: &str, offenders: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(path).expect("readable directory") {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        let file_type = entry.file_type().expect("entry type");
        if file_type.is_dir() {
            if entry.file_name() != "target" {
                scan(&path, needle, offenders);
            }
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension == "rs" || extension == "sh")
            && fs::read_to_string(&path).is_ok_and(|content| content.contains(needle))
        {
            offenders.push(path);
        }
    }
}
