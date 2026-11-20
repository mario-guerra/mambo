use contracts::{
    Accounting, EvidenceEnvelope, ModelInvocation, OutcomeStatus, RequestEnvelope, RiskTier,
    StageName, StageVerdict,
};
use orchestration::workflow::{PlanningRequest, TrustedRuntimeConfig, run_local};
use serde_json::json;
use stage_runner::{GatewayReply, InvocationFailure, testing::ScriptedGateway};
use std::{fs, path::PathBuf};
use tempfile::TempDir;

struct Fixture {
    artifacts: TempDir,
    checkouts: TempDir,
}
impl Fixture {
    fn new() -> Self {
        let artifacts = tempfile::tempdir().expect("artifact root");
        let checkouts = tempfile::tempdir().expect("checkout root");
        fs::create_dir_all(checkouts.path().join("fixture/src")).expect("source directory");
        fs::write(
            checkouts.path().join("fixture/src/lib.rs"),
            "pub fn fixture() {}\n",
        )
        .expect("source");
        Self {
            artifacts,
            checkouts,
        }
    }
    fn request(&self) -> PlanningRequest {
        let request: RequestEnvelope = serde_json::from_value(json!({
            "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-000000000111",
            "created_at":"2026-11-17T12:00:00Z", "type":"plan", "requester":{"principal":"operator","kind":"human"},
            "purpose":"Plan fixture", "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],
            "outcome":"Planning package", "risk":{"tier":"T0","reversibility":"reversible"},
            "authority":{"max_credential_ttl_seconds":300}, "budgets":{"wall_time_seconds":3600,"cost_usd":20.0},
            "execution_profile":{"plane_requirements":["linux-container"]}, "rollout_profile":"plan-only"
        })).expect("typed request");
        PlanningRequest {
            request,
            target_refs: vec!["fixture/repo@0123456789abcdef".to_owned()],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
        }
    }
    fn runtime(&self) -> TrustedRuntimeConfig {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        TrustedRuntimeConfig {
            checkout_root: self.checkouts.path().to_path_buf(),
            artifact_root: self.artifacts.path().to_path_buf(),
            repository_root: root.clone(),
            contract_root: root.join("contracts/stages"),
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
    fn run(
        &self,
        outputs: &[Result<&str, InvocationFailure>],
    ) -> Result<EvidenceEnvelope, orchestration::workflow::PlanningError> {
        run_local(
            self.request(),
            &self.runtime(),
            &mut Self::gateway(outputs),
            None,
        )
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

#[test]
fn happy_path_classifies_accounts_and_finishes_pending() {
    let envelope = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nREPORT\n```"),
        ])
        .expect("workflow");
    assert_eq!(envelope.policy.risk_tier, RiskTier::T2);
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    assert!(!sequence(&envelope).contains(&StageName::Revise));
    assert!((envelope.economics.model_cost_usd - 0.4).abs() < f64::EPSILON);
    assert!((envelope.economics.budget_utilization - 0.02).abs() < f64::EPSILON);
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
}
#[test]
fn critique_hold_hold_go_recritiques_every_revision() {
    let envelope = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: first"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: second"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nREPORT\n```"),
        ])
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
}
#[test]
fn happy_hold_reenters_through_revise_and_critique() {
    let envelope = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```\nDEFECT: residual"),
            ok("```verdict\nHOLD\n```\nDEFECT: concern"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```\nDEFECT: residual"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nREPORT\n```"),
        ])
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
}
#[test]
fn snapshot_seeds_first_review_sentinels_and_revise_stores_plan_diff() {
    let fixture = Fixture::new();
    fixture
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: first"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nREPORT\n```"),
        ])
        .expect("workflow");
    let request_artifacts = fixture
        .artifacts
        .path()
        .join("01900000-0000-7000-8000-000000000111");
    let stored: Vec<String> = fs::read_dir(request_artifacts)
        .expect("artifact root")
        .filter_map(|entry| {
            let path = entry.expect("entry").path();
            path.is_file()
                .then(|| String::from_utf8_lossy(&fs::read(&path).expect("artifact")).into_owned())
        })
        .collect();
    assert!(
        stored
            .iter()
            .any(|c| c.starts_with("FIRST REVIEW: no prior gate findings")),
        "first-review findings sentinel must be stored"
    );
    assert!(
        stored
            .iter()
            .any(|c| c.starts_with("FIRST REVIEW: no revision has occurred")),
        "first-review diff sentinel must be stored"
    );
    assert!(
        stored
            .iter()
            .any(|c| c == "REVISION PRODUCED NO TEXTUAL CHANGES."),
        "revise must store a plan diff artifact"
    );
    // Findings are header-wrapped so their bytes never collide with the
    // verbatim evaluator artifact inside a single gateway invocation.
    assert!(
        stored
            .iter()
            .any(|c| c.starts_with("GATE FINDINGS from the critique stage")),
        "critique findings must be stored under a distinct wrapped artifact"
    );
    assert!(
        stored
            .iter()
            .any(|c| c.starts_with("GATE FINDINGS from the happy-gate stage")),
        "happy-gate findings must be stored under a distinct wrapped artifact"
    );
}

#[test]
fn both_gate_exhaustions_preserve_final_critique_defects() {
    let critique = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: first"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: second"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: third"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: final critique"),
        ])
        .expect("critique exhaustion");
    assert_eq!(
        critique.outcome.escalation.as_ref().unwrap().defects,
        ["final critique"]
    );
    let happy = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```\nDEFECT: one"),
            ok("```verdict\nHOLD\n```"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```\nDEFECT: two"),
            ok("```verdict\nHOLD\n```"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```\nDEFECT: final verbatim"),
            ok("```verdict\nHOLD\n```"),
        ])
        .expect("happy exhaustion");
    let escalation = happy.outcome.escalation.as_ref().unwrap();
    assert_eq!(
        (escalation.gate.as_str(), escalation.iterations),
        ("happy-gate", 3)
    );
    assert_eq!(escalation.defects, ["final verbatim"]);
}
#[test]
fn happy_exhaustion_without_critique_defects_reports_frozen_contract_conflict() {
    let error = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nHOLD\n```"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nHOLD\n```"),
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nGO\n```"),
            ok("```verdict\nHOLD\n```"),
        ])
        .expect_err("empty final critique defects cannot satisfy frozen escalation schema");
    assert!(
        error
            .to_string()
            .contains("no final critique named defects")
    );
}

#[test]
fn nonretryable_stage_failure_creates_valid_abandoned_shape() {
    let envelope = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            Err(InvocationFailure::Tooling(
                "provider unavailable".to_owned(),
            )),
        ])
        .expect("abandoned envelope");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Abandoned);
    assert_eq!(
        sequence(&envelope),
        [
            StageName::IntakeClassify,
            StageName::ContextSnapshot,
            StageName::Architect,
            StageName::Critique
        ]
    );
    assert!(envelope.outcome.measures.as_ref().unwrap()[0].contains("provider unavailable"));

    let revise_failure = Fixture::new()
        .run(&[
            ok("```verdict\nREPORT\n```"),
            ok("```verdict\nHOLD\n```\nDEFECT: revise"),
            Err(InvocationFailure::Tooling("revision failed".to_owned())),
        ])
        .expect("failed revise still validates");
    assert_eq!(revise_failure.outcome.status, OutcomeStatus::Abandoned);
    assert_eq!(
        revise_failure.stages.last().unwrap().name,
        StageName::Revise
    );
}
