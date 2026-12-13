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
            "mambo_planning_test_{}_{}_{}",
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
            operator_guidance: None,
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
            artifact_database_url: std::env::var("MAMBO_TEST_WRITER_DATABASE_URL")
                .unwrap_or_default(),
            local_publish_repository: None,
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
/// An N7a-conformant tickets emission for runs that must reach a terminal
/// `Pending` outcome. The fixture request's first target path is
/// `src/lib.rs`, so the planning-time grammar enforcement (SALSA-2-15 glue)
/// derives parent ticket `lib` and rejects any tickets output lacking a
/// `# lib: …` preamble heading and at least one `# lib-<SUFFIX>: …` member;
/// a bare verdict block abandons the run at the tickets stage. The member
/// body also satisfies the commit-only member lint (gap #56).
const CONFORMANT_TICKETS: &str = "# lib: Fixture decomposition\n\n\
     Scope: one member implementing the fixture.\n\n\
     # lib-01: Implement the fixture function\n\n\
     Implement the fixture function and commit it under src/.\n\n\
     ## Live seams\n\n\
     None. The member exercises no stubbed external seam.\n\n\
     ```verdict\nREPORT\n```";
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
                ok(CONFORMANT_TICKETS),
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
                ok(CONFORMANT_TICKETS),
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
/// MAMBO-5-02 AC1: a live critique exhaustion whose final findings carry
/// N>1 open questions batches EVERY one into the escalation payload —
/// blocking defects verbatim first, then each residual question under the
/// `residual-clarification: ` prefix, traceable to its finding line — and
/// the escalated terminal narrates the request-envelope durable key the
/// answer-in-place resume needs.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn critique_exhaustion_batches_every_residual_clarification() {
    let db = DisposableStore::create().await;
    let final_critique = "```verdict\nHOLD\n```\n\
         DEFECT: needs-clarification: which auth provider backs the admin surface?\n\
         The export schedule needs-clarification: what retention window applies?\n\
         A second open item needs-clarification: which tenant tier ships first?";
    let envelope = Fixture::new()
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: needs-clarification: which auth provider?"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: needs-clarification: which auth provider?"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: needs-clarification: which auth provider?"),
                ok("```verdict\nREPORT\n```"),
                ok(final_critique),
            ],
        )
        .await
        .expect("critique clarification exhaustion");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
    let escalation = envelope.outcome.escalation.as_ref().unwrap();
    assert_eq!(
        (escalation.gate.as_str(), escalation.iterations),
        ("critique", 4)
    );
    assert_eq!(
        escalation.defects,
        [
            "needs-clarification: which auth provider backs the admin surface?",
            "residual-clarification: The export schedule needs-clarification: what retention \
             window applies?",
            "residual-clarification: A second open item needs-clarification: which tenant tier \
             ships first?",
        ]
    );
    let measures = envelope.outcome.measures.as_ref().expect("durable keys");
    let envelope_digest = measures
        .iter()
        .find_map(|measure| measure.strip_prefix("request-envelope: "))
        .expect("request-envelope durable key");
    let stored = db.get(envelope_digest).await;
    let stored_request: RequestEnvelope =
        serde_json::from_slice(&stored.content).expect("stored request envelope parses");
    assert_eq!(stored_request.id, envelope.request_id);
    db.teardown().await;
}

/// MAMBO-5-02 AC2 + AC5: question → answer → resume → pass without a second
/// submission. An exhausted clarification escalation is resolved with an
/// operator answers document; the durable facts reconstruct the SAME
/// planning request against a FRESH checkout pin; the resumed run starts at
/// the context snapshot (no intake — no second submission), routes
/// Snapshot → Revise, converges, carries the resume-basis and resume-pin
/// measures, and attributes total model spend to the original request.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn answered_clarification_resumes_the_same_run_at_revise() {
    use contracts::{AcceptanceBasis, DispositionResolutionV2, EvidenceOutcomeV2};
    use evidence::EvidenceStore;
    use orchestration::autonomy::LatestEnvelope;
    use orchestration::plan_resume::{
        CheckoutEnvironment, PlanResumeRequest, clarification_answers_measure, plan_resume_facts,
    };
    use orchestration::workflow::{run_resume_local, validate_terminal_envelope};

    let db = DisposableStore::create().await;
    // The planning harness provisions the artifact store only; the resume
    // chain walk also needs the evidence store in the same scratch database.
    let migrator = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &db.database,
    ))
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../evidence/migrations/0001_evidence_store.sql"
    ))
    .execute(&migrator)
    .await
    .unwrap();
    // The answers document carries operator-authored provenance (SALSA-2-14).
    sqlx::raw_sql(include_str!(
        "../../artifact-store/migrations/0002_operator_provenance.sql"
    ))
    .execute(&migrator)
    .await
    .unwrap();
    migrator.close().await;
    let evidence = EvidenceStore::new(db.writer.clone());

    let fixture = Fixture::new();
    let repo = fixture.checkouts.path().join("fixture");
    // The fresh-pin derivation reads `origin HEAD`; the fixture clone is its
    // own origin, exactly like a pinned factory checkout of the product repo.
    run_git(&repo, ["remote", "add", "origin", "."]);

    let escalated = fixture
        .run(
            &db.store,
            &[
                // product front door: GO with a brief
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: needs-clarification: which auth provider?"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: needs-clarification: which auth provider?"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: needs-clarification: which auth provider?"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: needs-clarification: which auth provider?"),
            ],
        )
        .await
        .expect("clarification exhaustion");
    assert_eq!(escalated.outcome.status, OutcomeStatus::Escalated);
    let escalated_bytes = serde_json::to_vec(&escalated).expect("encodable");
    let (escalation_seq, escalation_hash) = evidence
        .append_idempotent(&escalated_bytes)
        .await
        .expect("escalated terminal appends");

    // The operator answers IN the escalation thread: the answers document
    // lands in the CAS and the accepted disposition cites it.
    let answers_digest = db
        .store
        .put(
            b"1. The corporate OIDC provider backs the admin surface.\n",
            "text/markdown",
            artifact_store::Provenance::OperatorAuthored,
        )
        .await
        .expect("answers document persists");
    let latest = LatestEnvelope::parse(&escalated_bytes).expect("declared v0 parses");
    let resolution = latest.derived_v3(EvidenceOutcomeV2 {
        status: OutcomeStatus::Accepted,
        acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
        measures: Some(vec![clarification_answers_measure(&answers_digest)]),
        escalation: None,
        disposition: Some(DispositionResolutionV2 {
            artifact_digest: answers_digest.clone(),
            author: "operator/mario-guerra".to_owned(),
            resolves_evidence_seq: u64::try_from(escalation_seq).expect("valid seq"),
            resolves_record_hash: escalation_hash.clone(),
            // MAMBO-8-03: a new disposition states its reason.
            summary: Some("the answers name the OIDC provider the plan was missing".to_owned()),
        }),
    });
    evidence
        .append_disposition_resolution(
            &escalated.request_id.to_string(),
            escalation_seq,
            &escalation_hash,
            &serde_json::to_vec(&resolution).expect("encodable"),
        )
        .await
        .expect("answer disposition appends");

    // The operator amended the ticket: the product repository's head moves
    // past the pin the escalated run planned against.
    fs::write(
        repo.join("src/amended.rs"),
        "pub fn amended_after_answers() {}\n",
    )
    .expect("amendment");
    run_git(&repo, ["add", "."]);
    run_git(&repo, ["commit", "-qm", "operator amendment after answers"]);
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("read amended head");
    let fresh_sha = String::from_utf8(head.stdout)
        .expect("utf8")
        .trim()
        .to_owned();
    assert_ne!(fresh_sha, fixture.pinned_sha, "the head really moved");

    // Durable-facts reconstruction: same request, fresh pin.
    let facts = plan_resume_facts(
        &PlanResumeRequest {
            request_id: escalated.request_id,
            disposition_digest: answers_digest.clone(),
        },
        &fixture.runtime(),
        &CheckoutEnvironment {
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
        },
        &db.store,
        &evidence,
    )
    .await
    .expect("resume facts assemble");
    assert_eq!(facts.request.request.id, escalated.request_id);
    assert_eq!(
        facts.request.target_refs[0],
        format!("fixture/repo@{fresh_sha}"),
        "the resumed run plans against the current head, not the stale pin"
    );

    // The resumed run: snapshot, then revise with the answered findings,
    // then convergence — four invocations at 0.10 scripted spend each.
    let resumed = run_resume_local(
        facts.request,
        facts.seed,
        &fixture.runtime(),
        &mut Fixture::gateway(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nGO\n```"),
            // The tickets stage must render an N7a-conforming decomposition
            // (parent `lib`, from the fixture's `src/lib.rs` ticket path).
            ok(
                "# lib: resumed decomposition\n\n# lib-01: implement the answered plan\n\n\
                Body.\n\n```verdict\nREPORT\n```",
            ),
        ]),
        None,
        &db.store,
    )
    .await
    .expect("resumed run converges");
    assert_eq!(resumed.request_id, escalated.request_id, "same run");
    assert_eq!(
        resumed.outcome.status,
        OutcomeStatus::Pending,
        "resumed run converges: {:?} / stages {:?}",
        resumed.outcome.measures,
        sequence(&resumed)
    );
    assert_eq!(
        sequence(&resumed),
        [
            StageName::ContextSnapshot,
            StageName::Revise,
            StageName::Critique,
            StageName::HappyGate,
            StageName::Tickets
        ],
        "no intake and no second submission: the run resumes at revise"
    );
    let measures = resumed.outcome.measures.as_ref().expect("resume measures");
    assert!(
        measures.contains(&format!("resume-basis: HumanVerdict {answers_digest}")),
        "the terminal narrates the answer disposition it resumed from: {measures:?}"
    );
    assert!(
        measures.contains(&format!("resume-pin: fixture/repo@{fresh_sha}")),
        "the terminal narrates the fresh checkout pin: {measures:?}"
    );
    // AC5: total spend attributes to the original request — the prior
    // segment's spend plus the resumed segment's four invocations.
    let expected = escalated.economics.model_cost_usd + 0.40;
    assert!(
        (resumed.economics.model_cost_usd - expected).abs() < 1e-9,
        "spend {} must equal prior {} + resumed 0.40",
        resumed.economics.model_cost_usd,
        escalated.economics.model_cost_usd
    );

    // The full store path: the chain already holds the escalated terminal
    // and the answer disposition, so the first-record idempotent append
    // (`EvidenceStore::append_idempotent`, the workflow's plain `append`
    // handler) can NEVER admit the resumed terminal — this is the defect a
    // resume routed through it would die on after spending real model
    // budget. The workflow's `append_resume` handler therefore uses
    // latest-record semantics, which land the terminal and converge on a
    // byte-identical replay.
    let resumed_bytes = validate_terminal_envelope(&resumed).expect("resumed terminal validates");
    let rejection = evidence
        .append_idempotent(&resumed_bytes)
        .await
        .expect_err("the first-record append path must reject a resumed terminal");
    assert!(
        rejection
            .to_string()
            .contains("different terminal envelope"),
        "unexpected rejection: {rejection}"
    );
    let (resumed_seq, resumed_hash) = evidence
        .append_latest_idempotent(&resumed_bytes)
        .await
        .expect("the resumed terminal appends against the latest record");
    let replay = evidence
        .append_latest_idempotent(&resumed_bytes)
        .await
        .expect("a byte-identical replay converges");
    assert_eq!(
        replay,
        (resumed_seq, resumed_hash.clone()),
        "replay returns the already-appended row, not a duplicate"
    );
    let records = evidence
        .get_by_request_id(&escalated.request_id.to_string())
        .await
        .expect("chain reads back");
    let latest = records.last().expect("chain is non-empty");
    assert_eq!(latest.seq, resumed_seq);
    assert_eq!(
        latest.envelope, resumed_bytes,
        "the resumed terminal is the chain's latest record"
    );
    match evidence::verify_chain(&db.writer)
        .await
        .expect("verification runs")
    {
        evidence::ChainVerification::Clean {
            records_checked, ..
        } => assert!(records_checked >= 3, "escalation, disposition, resume"),
        evidence::ChainVerification::Broken(defect) => {
            panic!("chain broken after resume append: {defect:?}")
        }
    }
    db.teardown().await;
}

/// Hill climbing: a critique exhaustion REJECTED by the operator arms a
/// REVISION take — a NEW planning request whose machine resumes at Revise
/// against the rejected draft, briefed by the rejection-basis document
/// (gate findings + binding rulings + world delta). The gates themselves
/// stay blind: the resumed run drives the standard stage sequence, and the
/// terminal lands on the NEW lineage with the revision-basis measure.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn rejected_exhaustion_arms_a_revision_take_on_a_new_lineage() {
    use contracts::{DispositionResolutionV2, EvidenceOutcomeV2};
    use evidence::EvidenceStore;
    use orchestration::autonomy::LatestEnvelope;
    use orchestration::plan_resume::{
        PlanRevisionBasis, plan_revision_facts, revision_basis_measure,
    };
    use orchestration::workflow::run_resume_local;

    let db = DisposableStore::create().await;
    let migrator = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &db.database,
    ))
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../evidence/migrations/0001_evidence_store.sql"
    ))
    .execute(&migrator)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../artifact-store/migrations/0002_operator_provenance.sql"
    ))
    .execute(&migrator)
    .await
    .unwrap();
    migrator.close().await;
    let evidence = EvidenceStore::new(db.writer.clone());

    let fixture = Fixture::new();

    // Take 1: plain critique-defect exhaustion — no clarification anywhere,
    // so gap #74's answer-in-place path can never claim this terminal.
    let escalated = fixture
        .run(
            &db.store,
            &[
                ok("```verdict\nGO\n```"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: the plan omits rollback"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: the plan omits rollback"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: the plan omits rollback"),
                ok("```verdict\nREPORT\n```"),
                ok("```verdict\nHOLD\n```\nDEFECT: the plan omits rollback"),
            ],
        )
        .await
        .expect("critique exhaustion");
    assert_eq!(escalated.outcome.status, OutcomeStatus::Escalated);
    let escalated_bytes = serde_json::to_vec(&escalated).expect("encodable");
    let (escalation_seq, escalation_hash) = evidence
        .append_idempotent(&escalated_bytes)
        .await
        .expect("escalated terminal appends");

    // The operator REJECTS the take with binding rulings.
    let rulings_digest = db
        .store
        .put(
            b"Ruling 1: rollback is mandatory; add a rollback section.\n",
            "text/markdown",
            artifact_store::Provenance::OperatorAuthored,
        )
        .await
        .expect("rulings document persists");
    let latest = LatestEnvelope::parse(&escalated_bytes).expect("declared v0 parses");
    let resolution = latest.derived_v3(EvidenceOutcomeV2 {
        status: OutcomeStatus::Rejected,
        acceptance_basis: None,
        measures: None,
        escalation: None,
        disposition: Some(DispositionResolutionV2 {
            artifact_digest: rulings_digest.clone(),
            author: "operator/mario-guerra".to_owned(),
            resolves_evidence_seq: u64::try_from(escalation_seq).expect("valid seq"),
            resolves_record_hash: escalation_hash.clone(),
            summary: Some("rulings recorded; the retry revises the draft".to_owned()),
        }),
    });
    evidence
        .append_disposition_resolution(
            &escalated.request_id.to_string(),
            escalation_seq,
            &escalation_hash,
            &serde_json::to_vec(&resolution).expect("encodable"),
        )
        .await
        .expect("rejection disposition appends");

    // The dispatch driver derives a FRESH request under a NEW planning
    // request id, carrying the revision basis.
    let mut revision_request = fixture.request();
    let new_id = uuid::Uuid::now_v7();
    revision_request.request.id = new_id;
    let basis = PlanRevisionBasis {
        rejected_planning_request_id: escalated.request_id,
        disposition_digest: rulings_digest.clone(),
    };
    let facts = plan_revision_facts(revision_request, &basis, &db.store, &evidence)
        .await
        .expect("revision facts assemble");
    assert_eq!(facts.request.request.id, new_id, "a NEW lineage");
    assert_eq!(
        facts.seed.prior_model_spend_usd, 0.0,
        "ancestry spend is already attributed under its own request ids"
    );
    assert_ne!(
        Some(facts.seed.request_envelope_digest.clone()),
        orchestration::plan_resume::request_envelope_digest(&escalated).ok(),
        "the revision plans under a FRESH envelope, never the rejected take's"
    );
    let expected_basis_measure = revision_basis_measure(&{
        use sha2::{Digest, Sha256};
        format!("sha256:{:x}", Sha256::digest(&escalated_bytes))
    });
    assert!(
        facts.seed.resume_measures.contains(&expected_basis_measure),
        "the seed narrates the consumed terminal: {:?}",
        facts.seed.resume_measures
    );
    // The revise briefing is the honest rejection-basis document.
    let briefing = db.get(&facts.seed.answered_findings_digest).await;
    let briefing = String::from_utf8(briefing.content).expect("utf8 basis");
    assert!(briefing.starts_with("REVISION BASIS"), "{briefing}");
    assert!(briefing.contains("REJECTED BY OPERATOR"), "{briefing}");
    assert!(briefing.contains("Ruling 1: rollback is mandatory"));
    assert!(briefing.contains("the plan omits rollback"));

    // The revision take runs the STANDARD stage sequence from Revise: the
    // gates are blind to how the run was armed.
    let revised = run_resume_local(
        facts.request,
        facts.seed,
        &fixture.runtime(),
        &mut Fixture::gateway(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nGO\n```"),
            ok(CONFORMANT_TICKETS),
        ]),
        None,
        &db.store,
    )
    .await
    .expect("revision take converges");
    assert_eq!(
        revised.request_id, new_id,
        "terminal lands on the new lineage"
    );
    assert_eq!(revised.outcome.status, OutcomeStatus::Pending);
    assert_eq!(
        sequence(&revised),
        [
            StageName::ContextSnapshot,
            StageName::Revise,
            StageName::Critique,
            StageName::HappyGate,
            StageName::Tickets
        ],
        "resumes at revise, then the ordinary gate run"
    );
    let measures = revised.outcome.measures.as_ref().expect("measures");
    assert!(
        measures.contains(&expected_basis_measure),
        "the terminal narrates its revision basis: {measures:?}"
    );
    assert!(
        (revised.economics.model_cost_usd - 0.40).abs() < 1e-9,
        "the new lineage accounts only its own four invocations: {}",
        revised.economics.model_cost_usd
    );
    // A fresh-keyed lineage appends through the ordinary first-record path.
    let revised_bytes = serde_json::to_vec(&revised).expect("encodable");
    evidence
        .append_idempotent(&revised_bytes)
        .await
        .expect("the new lineage's first record appends plainly");
    db.teardown().await;
}

#[test]
fn removed_artifact_root_variable_is_absent_from_sources_and_scripts() {
    let needle = format!("MAMBO_ARTIFACT_{}", "ROOT");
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
