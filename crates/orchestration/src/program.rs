//! Program-layer workflow (SALSA-3-34, ADR-0012 §Decision items 1–2): epic
//! intake, the PM stage that authors a PRD through the planning-class
//! critique → revise loop, and the deterministic PRD lint. The program
//! machine reuses the frozen planning stage machinery wherever a stage is
//! shared (context snapshot, critique, revise) by executing those stages
//! against the derived plan-envelope view of the program request.

use crate::workflow::{
    self, CaptureEmitter, MEDIA_TYPE_MARKDOWN, MEDIA_TYPE_PLAIN, PlanningError, PlanningRequest,
    ResolvedPlanningInvocation, StageExecutionRequest, StageRecordContent, TrustedRuntimeConfig,
    compute_probabilistic_stage, deterministic_report, escalated, execution_stage_id,
    failing_verdict, load_contract, named_defects, pending, put_bytes, put_json, record,
    substitute_inputs,
};
use artifact_store::ArtifactStore;
use chrono::Utc;
use contracts::{
    Economics, EvidenceOutcome, OutcomeStatus, PROGRAM_EVIDENCE_SCHEMA_VERSION,
    PROGRAM_STAGE_SCHEMA_VERSION, PolicyDecision, PolicyDecisionValue, PolicyRecord,
    ProgramEvidenceEnvelope, ProgramRequestEnvelope, ProgramStageName, ProgramStageRecord,
    Provenance, RiskTier, STAGE_SCHEMA_VERSION, StageContract, StageKind, StageName, StageVerdict,
    VerdictKind, prd_lint,
};
use evidence::telemetry::{
    RequestId, RequestReference, SpanScope, StageId, StageReference, Telemetry,
};
use policy::{POLICY_VERSION, WorkflowType, evaluate};
use serde::{Deserialize, Serialize};
use stage_runner::{
    AccountedGatewayInvoker, GatewayAccounting, GatewayInvoker, GatewayReply, InvocationFailure,
};
use std::{collections::BTreeMap, fs, path::Path};
use uuid::Uuid;

pub const PROGRAM_WORKFLOW_VERSION: &str = "program.v1";
/// Logical artifact carrying the PRD authored by the pm stage.
pub const PRD_ARTIFACT: &str = "prd.v1";
/// Logical artifact carrying the authoritative epic brief.
pub const EPIC_BRIEF_ARTIFACT: &str = "epic-brief.v1";
/// Logical artifact carrying the deterministic PRD lint report.
pub const PRD_LINT_REPORT_ARTIFACT: &str = "prd-lint-report.v1";
/// Logical artifact carrying the operator rejection note (or lint findings)
/// the pm stage must address on a rework pass.
pub const REJECTION_NOTE_ARTIFACT: &str = "rejection-note.v1";
/// First-run sentinel: the pm contract requires a rejection-note input, so
/// the intake stage seeds an explicit "nothing to address" signal.
pub const FIRST_RUN_REJECTION_NOTE: &str =
    "FIRST RUN: no rejection note exists for this program. Author the PRD from the epic alone.";

/// Durable, caller-supplied program data. It contains stable references only.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramRequest {
    pub request: ProgramRequestEnvelope,
    pub target_refs: Vec<String>,
    pub checkout_ref: String,
    pub context_budget_bytes: usize,
    /// Operator rejection note from Gate P, present only on the bounded
    /// rework run dispatched after `mambo approve prd --reject`.
    pub rejection_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramStageExecutionRequest {
    pub invocation: ResolvedPlanningInvocation,
    pub program: ProgramRequestEnvelope,
    pub rejection_note: Option<String>,
    pub name: ProgramStageName,
    pub sequence: u32,
    pub artifacts: BTreeMap<String, String>,
    pub risk_tier: Option<RiskTier>,
    pub prior_model_spend_usd: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramStageExecutionResult {
    pub record: ProgramStageRecord,
    pub artifacts: BTreeMap<String, String>,
    pub policy_decision: Option<PolicyDecision>,
    pub classified_risk: Option<RiskTier>,
    pub route_on_hold: Option<ProgramStageName>,
    pub max_loops: Option<u8>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramFailedStage {
    pub record: ProgramStageRecord,
    pub detail: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProgramStageExecutionResponse {
    Completed(ProgramStageExecutionResult),
    Failed(ProgramFailedStage),
}

/// The planning-v0 stage name a program stage is executed (and recorded)
/// under when it reuses the frozen planning machinery. The pm stage is
/// planning-class and runs as the architect slot; the prd lint is a
/// deterministic policy decision.
#[must_use]
pub const fn planning_alias(name: ProgramStageName) -> StageName {
    match name {
        ProgramStageName::IntakeClassify => StageName::IntakeClassify,
        ProgramStageName::ContextSnapshot => StageName::ContextSnapshot,
        ProgramStageName::Pm => StageName::Architect,
        ProgramStageName::Critique => StageName::Critique,
        ProgramStageName::Revise => StageName::Revise,
        ProgramStageName::PrdLint => StageName::PolicyDecision,
    }
}
const fn program_name_of(name: StageName) -> Option<ProgramStageName> {
    match name {
        StageName::IntakeClassify => Some(ProgramStageName::IntakeClassify),
        StageName::ContextSnapshot => Some(ProgramStageName::ContextSnapshot),
        StageName::Critique => Some(ProgramStageName::Critique),
        StageName::Revise => Some(ProgramStageName::Revise),
        _ => None,
    }
}

/// Loads a program stage contract (`program-stage-contract.v0`) and
/// name-erases it into the frozen planning [`StageContract`] shape so the
/// stage runner can execute it. The runner never reads the name; the
/// program layer supplies media type and route class itself.
pub fn load_program_contract(
    root: &Path,
    file: &str,
    expected_name: &str,
) -> Result<StageContract, PlanningError> {
    let path = root.join(file);
    let bytes = fs::read(&path)
        .map_err(|e| PlanningError::Contract(format!("failed to load {}: {e}", path.display())))?;
    let mut value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| PlanningError::Contract(format!("invalid {}: {e}", path.display())))?;
    if value["schema_version"] != PROGRAM_STAGE_SCHEMA_VERSION {
        return Err(PlanningError::Contract(format!(
            "{} does not declare {PROGRAM_STAGE_SCHEMA_VERSION}",
            path.display()
        )));
    }
    if value["name"] != expected_name {
        return Err(PlanningError::Contract(format!(
            "{} is not the {expected_name} stage contract",
            path.display()
        )));
    }
    value["schema_version"] = serde_json::json!(STAGE_SCHEMA_VERSION);
    value["name"] = serde_json::json!(StageName::Architect.as_str());
    if value
        .get("verdict_spec")
        .and_then(|spec| spec.get("route_on_hold"))
        .is_some_and(|route| !route.is_null())
    {
        // Program routes (e.g. prd-lint → pm) are not planning stage names;
        // the program machine owns hold routing, so the erased view routes
        // to the planning revise slot purely to satisfy the frozen type.
        value["verdict_spec"]["route_on_hold"] = serde_json::json!(StageName::Revise.as_str());
    }
    serde_json::from_value(value)
        .map_err(|e| PlanningError::Contract(format!("invalid {}: {e}", path.display())))
}

/// Loads the pm stage contract in its runner-executable (name-erased) form.
pub fn load_pm_contract(root: &Path) -> Result<StageContract, PlanningError> {
    load_program_contract(root, "pm.v0.json", "pm")
}
fn load_prd_lint_contract(root: &Path) -> Result<StageContract, PlanningError> {
    load_program_contract(root, "prd-lint.v0.json", "prd-lint")
}

/// The worked `Named invariants:` example the PRD authoring contract
/// carries (MAMBO-3-62). Both entries cite requirement text the example
/// PRD in [`prd_instruction`] names verbatim, so the example is itself a
/// conforming declaration rather than a sketch.
pub const NAMED_INVARIANTS_EXAMPLE: &str = "\
     Named invariants:\n\
     - INV-1: A refund is never issued twice for the same order. \
     (from: P0: Issue refunds)\n\
     - INV-2: An order never leaves the queue without a terminal outcome. \
     (from: P0: Drain the order queue)";

/// The deterministic PRD document contract appended to every pm-stage
/// prompt, mirroring the tickets grammar instruction: the hash-pinned pm
/// skill describes the PRD shape, and this instruction communicates the
/// byte-exact obligations the prd-lint stage enforces.
#[must_use]
pub fn prd_instruction(budget_usd: f64) -> String {
    format!(
        "\n\nPRD DOCUMENT CONTRACT (deterministic; enforced byte-exactly by the \
         prd-lint stage — a violation forces a rework pass):\n\
         - This phase produces a requirements document, not an implementation \
         plan. Do NOT require or emit implementation members, generated tickets, \
         exact deliverable-path lists, dependency DAGs, package-manifest \
         ownership, or test-registry ownership; the later architecture and \
         decomposition stages own those artifacts.\n\
         - The document MUST contain each of these sections as a markdown \
         heading: Executive Summary, Problem Statement, User Personas, User \
         Journeys, Feature Requirements.\n\
         - Feature Requirements MUST be prioritized (P0, P1, P2); every P0 \
         requirement MUST carry at least one binary acceptance criterion \
         (a `- [ ]` checkbox line or a MUST statement) before the next \
         requirement or section begins.\n\
         - The document MUST state the program planning-run spend ceiling on a \
         line of the exact form `Budget envelope: ${budget_usd:.2} USD`. This \
         line is pipeline accounting metadata only; it does not replace or \
         reinterpret product, feature, session, or delivery budgets from the \
         epic, which MUST remain separately stated.\n\
         - NAMED INVARIANTS (optional section, strongly recommended): each \
         behavioral P0 requirement SHOULD yield at least one named invariant. \
         Declare them in one block opened by a line whose text is exactly \
         `{marker}`, followed by `- INV-<N>: <single-sentence behavioral claim> \
         (from: <requirement ref>)` entries. Worked example:\n\
         {NAMED_INVARIANTS_EXAMPLE}\n\
         - If the rejection-note input is not the FIRST RUN sentinel, it carries \
         operator rejection feedback or lint findings; address every item.",
        marker = prd_lint::NAMED_INVARIANTS_MARKER,
    )
}

fn compiled_authority_instruction() -> &'static str {
    "\n\nCOMPILED EPIC AUTHORITY MODE (deterministic): author only explanatory \
     narrative under Executive Summary, Problem Statement, User Personas, and \
     User Journeys. Do not author Feature Requirements, named invariants, \
     acceptance tables, or binding policy. After generation, the pipeline \
     discards those model-authored sections and replaces them with binding P0s, \
     invariants, acceptance mappings, and the complete verbatim pinned epic. In \
     this mode, each P0's binary-acceptance obligation is satisfied by its exact \
     row or rows in the machine-generated Canonical Acceptance Traceability \
     table; local `- [ ]` or `MUST` lines directly beneath each P0 are neither \
     required nor permitted. Do not HOLD for their absence."
}

fn canonicalize_budget_envelope(document: &str, budget_usd: f64) -> String {
    let budget_line = format!("Budget envelope: ${budget_usd:.2} USD");
    let had_trailing_newline = document.ends_with('\n');
    let mut lines = document
        .lines()
        .filter(|line| !line.trim_start().starts_with("Budget envelope:"))
        .collect::<Vec<_>>();
    lines.dedup_by(|left, right| left.trim().is_empty() && right.trim().is_empty());
    let insert_at = usize::from(lines.first().is_some_and(|line| line.starts_with('#')));
    lines.insert(insert_at, &budget_line);
    let mut canonical = lines.join("\n");
    if had_trailing_newline || canonical.is_empty() {
        canonical.push('\n');
    }
    canonical
}

fn assemble_authoritative_prd(
    document: &str,
    budget_usd: f64,
    authority_sections: Option<&str>,
) -> String {
    let Some(authority_sections) = authority_sections else {
        return canonicalize_budget_envelope(document, budget_usd);
    };
    let verdict_at = document.rfind("```verdict");
    let (body, verdict) = verdict_at.map_or((document, ""), |at| document.split_at(at));
    let feature_at = body
        .find("\n## Feature Requirements")
        .map(|at| at + 1)
        .or_else(|| body.starts_with("## Feature Requirements").then_some(0));
    let narrative = feature_at.map_or(body, |at| &body[..at]);
    let mut assembled = canonicalize_budget_envelope(narrative.trim_end(), budget_usd);
    assembled.push_str(
        "\n> The sections above are explanatory narrative. They cannot add, remove, or reinterpret the machine-generated binding authority below.\n\n",
    );
    assembled.push_str(authority_sections);
    if !authority_sections.ends_with('\n') {
        assembled.push('\n');
    }
    if !verdict.is_empty() {
        assembled.push('\n');
        assembled.push_str(verdict.trim_start());
        if document.ends_with('\n') {
            assembled.push('\n');
        }
    }
    assembled
}

/// Appends the deterministic PRD contract to authoring prompts and ensures the
/// machine-owned authority survives every probabilistic rewrite.
struct PrdInstructionInvoker<'a, G> {
    inner: &'a mut G,
    instruction: String,
    canonical_budget_usd: Option<f64>,
    authority_sections: Option<String>,
}
impl<G: GatewayInvoker> GatewayInvoker for PrdInstructionInvoker<'_, G> {
    fn invoke(&mut self, prompt: &str) -> Result<GatewayReply, InvocationFailure> {
        let mut reply = self
            .inner
            .invoke(&format!("{prompt}{}", self.instruction))?;
        if let Some(budget_usd) = self.canonical_budget_usd {
            reply.output = assemble_authoritative_prd(
                &reply.output,
                budget_usd,
                self.authority_sections.as_deref(),
            );
        }
        Ok(reply)
    }
}
impl<G: AccountedGatewayInvoker> AccountedGatewayInvoker for PrdInstructionInvoker<'_, G> {
    fn take_accounting(&mut self) -> GatewayAccounting {
        self.inner.take_accounting()
    }
}

async fn compiled_epic_authority(
    artifacts: &BTreeMap<String, String>,
    store: &ArtifactStore,
) -> Result<Option<String>, PlanningError> {
    let epic_ref = artifacts
        .get(EPIC_BRIEF_ARTIFACT)
        .cloned()
        .ok_or_else(|| PlanningError::MissingArtifact(EPIC_BRIEF_ARTIFACT.to_owned()))?;
    let epic = store
        .get(&epic_ref)
        .await?
        .ok_or(PlanningError::MissingArtifact(epic_ref))?;
    let epic = String::from_utf8(epic.content)
        .map_err(|_| PlanningError::Validation("epic brief is not valid UTF-8".to_owned()))?;
    prd_lint::render_epic_authority(&epic)
        .map_err(|errors| PlanningError::Validation(errors.join("; ")))
}

fn render_violations(violations: &[prd_lint::Violation]) -> Vec<String> {
    violations
        .iter()
        .map(|violation| {
            format!(
                "{} (line {}): {} Remedy: {}",
                violation.rule, violation.line, violation.message, violation.remedy
            )
        })
        .collect()
}

/// Builds the planning-shaped view of a program stage request so shared
/// stages execute through the frozen planning machinery unchanged.
fn planning_view(request: &ProgramStageExecutionRequest) -> StageExecutionRequest {
    StageExecutionRequest {
        invocation: request.invocation.clone(),
        name: planning_alias(request.name),
        sequence: request.sequence,
        artifacts: request.artifacts.clone(),
        risk_tier: request.risk_tier,
        prior_model_spend_usd: request.prior_model_spend_usd,
    }
}

pub async fn execute_program_stage<G: AccountedGatewayInvoker>(
    request: ProgramStageExecutionRequest,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<ProgramStageExecutionResult, PlanningError> {
    match request.name {
        ProgramStageName::ContextSnapshot
        | ProgramStageName::Critique
        | ProgramStageName::Revise => {
            let name = request.name;
            let result = if matches!(name, ProgramStageName::Critique | ProgramStageName::Revise) {
                let budget_usd = request.program.budgets.cost_usd;
                let compiled_authority = compiled_epic_authority(&request.artifacts, store).await?;
                let mut instruction = prd_instruction(budget_usd);
                if compiled_authority.is_some() {
                    instruction.push_str(compiled_authority_instruction());
                }
                let authority_sections = (name == ProgramStageName::Revise)
                    .then_some(compiled_authority)
                    .flatten();
                let mut invoker = PrdInstructionInvoker {
                    inner: gateway,
                    instruction,
                    canonical_budget_usd: (name == ProgramStageName::Revise).then_some(budget_usd),
                    authority_sections,
                };
                workflow::execute_stage(
                    planning_view(&request),
                    &mut invoker,
                    telemetry,
                    workflow_span,
                    request_ref,
                    store,
                )
                .await?
            } else {
                workflow::execute_stage(
                    planning_view(&request),
                    gateway,
                    telemetry,
                    workflow_span,
                    request_ref,
                    store,
                )
                .await?
            };
            let mut artifacts = result.artifacts;
            // The frozen revise contract emits `plan.v1`; on the program
            // chain that document *is* the PRD, so the logical prd handle
            // follows every revision.
            if name == ProgramStageName::Revise
                && let Some(plan_ref) = artifacts.get("plan.v1").cloned()
            {
                artifacts.insert(PRD_ARTIFACT.to_owned(), plan_ref);
            }
            Ok(ProgramStageExecutionResult {
                record: ProgramStageRecord::from_planning(result.record, name),
                artifacts,
                policy_decision: result.policy_decision,
                classified_risk: result.classified_risk,
                route_on_hold: result.route_on_hold.and_then(program_name_of),
                max_loops: result.max_loops,
            })
        }
        ProgramStageName::IntakeClassify => {
            execute_program_intake(request, telemetry, workflow_span, request_ref, store).await
        }
        ProgramStageName::Pm => {
            execute_pm_stage(
                request,
                gateway,
                telemetry,
                workflow_span,
                request_ref,
                store,
            )
            .await
        }
        ProgramStageName::PrdLint => {
            execute_prd_lint(request, telemetry, workflow_span, request_ref, store).await
        }
    }
}

async fn execute_program_intake(
    request: ProgramStageExecutionRequest,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<ProgramStageExecutionResult, PlanningError> {
    let started_at = Utc::now();
    let mut contract = load_contract(&request.invocation.contract_root, StageName::IntakeClassify)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    let mut artifacts = request.artifacts;
    let classification = intake::classify_landed_program_request_with_root(
        &request.program.targets,
        &request.invocation.repository_root,
    )?;
    // The verbatim program envelope is the chain's first stage artifact so
    // Gate P can recover it for the bounded rework dispatch.
    let program_ref = put_json(store, &request.program).await?;
    artifacts.insert("program-request.v0".to_owned(), program_ref.clone());
    // Derived plan-envelope view: the frozen planning contracts resolve
    // their request input against this logical name.
    artifacts.insert(
        "request-envelope.v0".to_owned(),
        put_json(store, &request.invocation.request.request).await?,
    );
    let risk_ref = put_json(store, &classification.tier.as_str()).await?;
    artifacts.insert("risk-tier.v0".to_owned(), risk_ref.clone());
    let epic_path = request
        .program
        .targets
        .first()
        .and_then(|target| target.paths.as_ref())
        .and_then(|paths| paths.first())
        .ok_or_else(|| {
            PlanningError::Validation("program request declares no epic path".to_owned())
        })?;
    let epic =
        fs::read_to_string(request.invocation.pinned_checkout.join(epic_path)).map_err(|e| {
            PlanningError::Validation(format!("epic brief {epic_path} unreadable: {e}"))
        })?;
    artifacts.insert(
        EPIC_BRIEF_ARTIFACT.to_owned(),
        put_bytes(store, epic.as_bytes(), MEDIA_TYPE_MARKDOWN).await?,
    );
    let note = request
        .rejection_note
        .clone()
        .unwrap_or_else(|| FIRST_RUN_REJECTION_NOTE.to_owned());
    artifacts.insert(
        REJECTION_NOTE_ARTIFACT.to_owned(),
        put_bytes(store, note.as_bytes(), MEDIA_TYPE_PLAIN).await?,
    );
    let decision = PolicyDecision {
        decision: if classification.tier == RiskTier::T3 {
            PolicyDecisionValue::HumanApprovalRequired
        } else {
            PolicyDecisionValue::AutoProceed
        },
        rule: format!("{}@{}", classification.rule, POLICY_VERSION),
        at: Utc::now(),
    };
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);
    let planning_record = record(
        &contract,
        deterministic_report(StageVerdict::Pass),
        started_at,
        Utc::now(),
        StageRecordContent {
            artifacts: vec![program_ref, risk_ref],
            defects: Vec::new(),
            invocations: Vec::new(),
            pre_failure: None,
        },
    );
    Ok(ProgramStageExecutionResult {
        record: ProgramStageRecord::from_planning(
            planning_record,
            ProgramStageName::IntakeClassify,
        ),
        artifacts,
        policy_decision: Some(decision),
        classified_risk: Some(classification.tier),
        route_on_hold: contract
            .verdict_spec
            .route_on_hold
            .and_then(program_name_of),
        max_loops: contract.verdict_spec.max_loops,
    })
}

async fn execute_pm_stage<G: AccountedGatewayInvoker>(
    request: ProgramStageExecutionRequest,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<ProgramStageExecutionResult, PlanningError> {
    let started_at = Utc::now();
    let mut contract = load_pm_contract(&request.invocation.contract_root)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    let mut artifacts = request.artifacts;
    substitute_inputs(&mut contract, &artifacts)?;
    let risk = request
        .risk_tier
        .ok_or_else(|| PlanningError::Validation("pm stage has no classified risk".to_owned()))?;
    // The pm stage is planning-class: it is governed by the planning-loop
    // authoring slot of the frozen risk policy (ADR-0012 §Decision item 2).
    let decision = Some(
        evaluate(
            WorkflowType::PlanningLoop,
            risk,
            StageName::Architect,
            Utc::now(),
        )
        .map_err(|e| PlanningError::Contract(e.to_string()))?,
    );
    let authority_sections = compiled_epic_authority(&artifacts, store).await?;
    let mut emitter = CaptureEmitter::default();
    let staged = workflow::StagedInputs::materialize(store, &contract).await?;
    let config = staged.runner_config(&request.invocation.repository_root);
    let mut instruction = prd_instruction(request.program.budgets.cost_usd);
    if authority_sections.is_some() {
        instruction.push_str(compiled_authority_instruction());
    }
    let mut invoker = PrdInstructionInvoker {
        inner: gateway,
        instruction,
        canonical_budget_usd: Some(request.program.budgets.cost_usd),
        authority_sections,
    };
    let accounted = compute_probabilistic_stage(&config, &contract, &mut invoker, &mut emitter)?;
    drop(staged);
    if accounted.report.taxonomy == Some(stage_runner::FailureTaxonomy::BudgetDailyCeiling) {
        return Err(PlanningError::DailyCeiling);
    }
    let output = accounted
        .output
        .ok_or_else(|| PlanningError::Validation("pm stage has no output".to_owned()))?;
    let output_ref = put_bytes(store, output.as_bytes(), MEDIA_TYPE_MARKDOWN).await?;
    // The pm contract's expected outputs map the one document to both its
    // program handle (prd.v1) and the planning-loop handle (plan.v1) the
    // frozen critique/revise contracts consume.
    for logical in &contract.expected_outputs {
        artifacts.insert(logical.clone(), output_ref.clone());
    }
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);
    let defects = named_defects(&output);
    let planning_record = record(
        &contract,
        accounted.report,
        started_at,
        Utc::now(),
        StageRecordContent {
            artifacts: vec![output_ref],
            defects,
            invocations: accounted.model_invocations,
            pre_failure: None,
        },
    );
    Ok(ProgramStageExecutionResult {
        record: ProgramStageRecord::from_planning(planning_record, ProgramStageName::Pm),
        artifacts,
        policy_decision: decision,
        classified_risk: None,
        route_on_hold: None,
        max_loops: None,
    })
}

async fn execute_prd_lint(
    request: ProgramStageExecutionRequest,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<ProgramStageExecutionResult, PlanningError> {
    let started_at = Utc::now();
    let mut contract = load_prd_lint_contract(&request.invocation.contract_root)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    let mut artifacts = request.artifacts;
    let prd_ref = artifacts
        .get(PRD_ARTIFACT)
        .cloned()
        .ok_or_else(|| PlanningError::MissingArtifact(PRD_ARTIFACT.to_owned()))?;
    let prd = store
        .get(&prd_ref)
        .await?
        .ok_or(PlanningError::MissingArtifact(prd_ref))?;
    let content = String::from_utf8(prd.content)
        .map_err(|_| PlanningError::Validation("prd is not valid UTF-8".to_owned()))?;
    let epic_ref = artifacts
        .get(EPIC_BRIEF_ARTIFACT)
        .cloned()
        .ok_or_else(|| PlanningError::MissingArtifact(EPIC_BRIEF_ARTIFACT.to_owned()))?;
    let epic = store
        .get(&epic_ref)
        .await?
        .ok_or(PlanningError::MissingArtifact(epic_ref))?;
    let epic_content = String::from_utf8(epic.content)
        .map_err(|_| PlanningError::Validation("epic brief is not valid UTF-8".to_owned()))?;
    let violations =
        prd_lint::lint_prd_with_epic(&content, request.program.budgets.cost_usd, &epic_content);
    let defects = render_violations(&violations);
    let verdict = if violations.is_empty() {
        StageVerdict::Pass
    } else {
        StageVerdict::Fail
    };
    let verdict_text = if defects.is_empty() {
        "PRD LINT: pass — no violations.".to_owned()
    } else {
        format!("PRD LINT: fail\n{}", defects.join("\n"))
    };
    // MAMBO-3-62: the named-invariant convention is opt-in, so its state
    // is recorded explicitly on every report — an absent section is a
    // stated skip, never a silent one.
    let report_text = format!(
        "{verdict_text}\n{}",
        prd_lint::named_invariants_record(&content)
    );
    let report_ref = put_bytes(store, report_text.as_bytes(), MEDIA_TYPE_PLAIN).await?;
    artifacts.insert(PRD_LINT_REPORT_ARTIFACT.to_owned(), report_ref.clone());
    if !violations.is_empty() {
        // Surface the deterministic findings to the bounded pm rework pass
        // through the rejection-note input the pm contract already consumes.
        let note = format!(
            "PRD LINT REJECTION: the previous PRD violated the deterministic \
             document contract. Fix every finding:\n{}",
            defects.join("\n")
        );
        artifacts.insert(
            REJECTION_NOTE_ARTIFACT.to_owned(),
            put_bytes(store, note.as_bytes(), MEDIA_TYPE_PLAIN).await?,
        );
    }
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);
    let planning_record = record(
        &contract,
        deterministic_report(verdict),
        started_at,
        Utc::now(),
        StageRecordContent {
            artifacts: vec![report_ref],
            defects,
            invocations: Vec::new(),
            pre_failure: None,
        },
    );
    Ok(ProgramStageExecutionResult {
        record: ProgramStageRecord::from_planning(planning_record, ProgramStageName::PrdLint),
        artifacts,
        policy_decision: None,
        classified_risk: None,
        // The contract names the pm stage; the erased view was rewritten to
        // the planning revise slot, so the program route is restated here.
        route_on_hold: Some(ProgramStageName::Pm),
        max_loops: contract.verdict_spec.max_loops,
    })
}

fn stage_span(
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    contract: &StageContract,
) -> Option<SpanScope> {
    telemetry.zip(workflow_span).and_then(|(t, parent)| {
        StageId::from_bytes(*contract.stage_id.as_bytes())
            .map(|id| t.stage_span(parent, request_ref, &StageReference::new(id, contract.name)))
    })
}

pub fn program_failed_stage(
    request: &ProgramStageExecutionRequest,
    detail: String,
    accounting: GatewayAccounting,
) -> Result<ProgramFailedStage, PlanningError> {
    let contract = match request.name {
        ProgramStageName::Pm => {
            let mut contract = load_pm_contract(&request.invocation.contract_root)?;
            contract.request_id = request.program.id;
            contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
            contract
        }
        ProgramStageName::PrdLint => {
            let mut contract = load_prd_lint_contract(&request.invocation.contract_root)?;
            contract.request_id = request.program.id;
            contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
            contract
        }
        other => {
            let mut contract =
                load_contract(&request.invocation.contract_root, planning_alias(other))?;
            contract.request_id = request.program.id;
            contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
            contract
        }
    };
    let verdict = failing_verdict(contract.verdict_spec.kind);
    let started_at = Utc::now();
    let pre_failure = (contract.kind == StageKind::Probabilistic
        && accounting.model_invocations.is_empty())
    .then(|| {
        if detail == workflow::DAILY_CEILING_DEFECT {
            contracts::PreInvocationFailure::BudgetAdmissionRefused
        } else {
            contracts::PreInvocationFailure::DispatchTimeout
        }
    });
    let report = stage_runner::RunReport {
        verdict,
        attempts: 1,
        format_repairs: 0,
        pre_invocation_budget_refusal: false,
        taxonomy: None,
        output: None,
    };
    let planning_record = record(
        &contract,
        report,
        started_at,
        Utc::now(),
        StageRecordContent {
            artifacts: Vec::new(),
            defects: vec![detail.clone()],
            invocations: accounting.model_invocations,
            pre_failure,
        },
    );
    Ok(ProgramFailedStage {
        record: ProgramStageRecord::from_planning(planning_record, request.name),
        detail,
    })
}

pub fn program_fallback_failed_stage(
    request: &ProgramStageExecutionRequest,
    detail: String,
) -> ProgramFailedStage {
    let deterministic = matches!(
        request.name,
        ProgramStageName::IntakeClassify
            | ProgramStageName::ContextSnapshot
            | ProgramStageName::PrdLint
    );
    let verdict_kind = match request.name {
        ProgramStageName::IntakeClassify
        | ProgramStageName::ContextSnapshot
        | ProgramStageName::PrdLint => VerdictKind::PassFail,
        ProgramStageName::Critique => VerdictKind::GoHold,
        ProgramStageName::Pm | ProgramStageName::Revise => VerdictKind::ReportOnly,
    };
    let started_at = Utc::now();
    ProgramFailedStage {
        record: ProgramStageRecord {
            stage_id: Uuid::now_v7(),
            name: request.name,
            kind: if deterministic {
                StageKind::Deterministic
            } else {
                StageKind::Probabilistic
            },
            verdict_kind,
            verdict: failing_verdict(verdict_kind),
            defects: Some(vec![detail.clone()]),
            started_at,
            ended_at: Utc::now(),
            attempts: 1,
            format_repairs: (!deterministic).then_some(0),
            execution_plane: None,
            artifacts: Some(Vec::new()),
            pre_invocation_failure: (!deterministic)
                .then_some(contracts::PreInvocationFailure::DispatchTimeout),
            model_invocations: None,
        },
        detail,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Intake,
    Snapshot,
    Pm,
    Critique,
    Revise,
    PrdLint,
    Terminal,
}

pub struct ProgramMachine {
    invocation: ResolvedPlanningInvocation,
    program: ProgramRequestEnvelope,
    rejection_note: Option<String>,
    phase: Phase,
    sequence: u32,
    risk: Option<RiskTier>,
    artifacts: BTreeMap<String, String>,
    stages: Vec<ProgramStageRecord>,
    decisions: Vec<PolicyDecision>,
    critique_holds: u32,
    lint_failures: u32,
    final_critique_defects: Vec<String>,
    model_spend_usd: f64,
    outcome: Option<EvidenceOutcome>,
}
impl ProgramMachine {
    pub fn new(
        request: ProgramRequest,
        runtime: &TrustedRuntimeConfig,
    ) -> Result<Self, PlanningError> {
        let planning = PlanningRequest {
            request: request.request.derived_plan_envelope(),
            target_refs: request.target_refs,
            checkout_ref: request.checkout_ref,
            context_budget_bytes: request.context_budget_bytes,
            operator_guidance: None,
        };
        Ok(Self {
            invocation: runtime.resolve(&planning)?,
            program: request.request,
            rejection_note: request.rejection_note,
            phase: Phase::Intake,
            sequence: 0,
            risk: None,
            artifacts: BTreeMap::new(),
            stages: Vec::new(),
            decisions: Vec::new(),
            critique_holds: 0,
            lint_failures: 0,
            final_critique_defects: Vec::new(),
            model_spend_usd: 0.0,
            outcome: None,
        })
    }
    #[must_use]
    pub const fn next_stage(&self) -> Option<ProgramStageName> {
        match self.phase {
            Phase::Intake => Some(ProgramStageName::IntakeClassify),
            Phase::Snapshot => Some(ProgramStageName::ContextSnapshot),
            Phase::Pm => Some(ProgramStageName::Pm),
            Phase::Critique => Some(ProgramStageName::Critique),
            Phase::Revise => Some(ProgramStageName::Revise),
            Phase::PrdLint => Some(ProgramStageName::PrdLint),
            Phase::Terminal => None,
        }
    }
    pub fn stage_request(&mut self) -> Option<ProgramStageExecutionRequest> {
        let name = self.next_stage()?;
        self.sequence += 1;
        Some(ProgramStageExecutionRequest {
            invocation: self.invocation.clone(),
            program: self.program.clone(),
            rejection_note: self.rejection_note.clone(),
            name,
            sequence: self.sequence,
            artifacts: self.artifacts.clone(),
            risk_tier: self.risk,
            prior_model_spend_usd: self.model_spend_usd,
        })
    }
    pub fn apply_response(
        &mut self,
        response: ProgramStageExecutionResponse,
    ) -> Result<(), PlanningError> {
        match response {
            ProgramStageExecutionResponse::Completed(result) => self.apply(result),
            ProgramStageExecutionResponse::Failed(failure) => {
                let expected = self.next_stage().ok_or_else(|| {
                    PlanningError::Validation("terminal workflow received a failure".to_owned())
                })?;
                if failure.record.name != expected {
                    return Err(PlanningError::Validation(
                        "failed stage did not match requested stage".to_owned(),
                    ));
                }
                self.add_record_spend(&failure.record);
                if self.risk.is_none() {
                    self.risk = Some(RiskTier::T3);
                }
                self.stages.push(failure.record);
                self.outcome = Some(EvidenceOutcome {
                    status: OutcomeStatus::Abandoned,
                    acceptance_basis: None,
                    measures: Some(vec![failure.detail]),
                    escalation: None,
                });
                self.phase = Phase::Terminal;
                Ok(())
            }
        }
    }
    fn apply(&mut self, result: ProgramStageExecutionResult) -> Result<(), PlanningError> {
        let expected = self.next_stage().ok_or_else(|| {
            PlanningError::Validation("terminal workflow received a stage".to_owned())
        })?;
        if result.record.name != expected {
            return Err(PlanningError::Validation(format!(
                "expected {}, got {}",
                expected.as_str(),
                result.record.name.as_str()
            )));
        }
        let max_loops = result.max_loops;
        if expected == ProgramStageName::IntakeClassify {
            self.risk = Some(result.classified_risk.ok_or_else(|| {
                PlanningError::Validation("intake omitted classification".to_owned())
            })?);
        }
        self.artifacts.extend(result.artifacts);
        if let Some(decision) = result.policy_decision {
            self.decisions.push(decision);
        }
        let verdict = result.record.verdict;
        let defects = result.record.defects.clone().unwrap_or_default();
        self.add_record_spend(&result.record);
        self.stages.push(result.record);
        self.phase = match expected {
            ProgramStageName::IntakeClassify => Phase::Snapshot,
            ProgramStageName::ContextSnapshot => Phase::Pm,
            ProgramStageName::Pm => Phase::Critique,
            ProgramStageName::Revise => Phase::Critique,
            ProgramStageName::Critique => {
                self.final_critique_defects = defects;
                if verdict == StageVerdict::Go {
                    Phase::PrdLint
                } else {
                    if result.route_on_hold != Some(ProgramStageName::Revise) {
                        return Err(PlanningError::Contract(
                            "critique HOLD does not route to revise".to_owned(),
                        ));
                    }
                    self.critique_holds += 1;
                    let limit = max_loops.filter(|v| *v > 0).ok_or_else(|| {
                        PlanningError::Contract("critique has no positive max_loops".to_owned())
                    })?;
                    if self.critique_holds >= u32::from(limit) {
                        self.outcome = Some(escalated(
                            "critique",
                            self.critique_holds,
                            self.final_critique_defects.clone(),
                        ));
                        Phase::Terminal
                    } else {
                        Phase::Revise
                    }
                }
            }
            ProgramStageName::PrdLint => {
                if verdict == StageVerdict::Pass {
                    self.outcome = Some(pending());
                    Phase::Terminal
                } else {
                    if result.route_on_hold != Some(ProgramStageName::Pm) {
                        return Err(PlanningError::Contract(
                            "prd-lint FAIL does not route to pm".to_owned(),
                        ));
                    }
                    self.lint_failures += 1;
                    let limit = max_loops.filter(|v| *v > 0).ok_or_else(|| {
                        PlanningError::Contract("prd-lint has no positive max_loops".to_owned())
                    })?;
                    if self.lint_failures >= u32::from(limit) {
                        self.outcome = Some(escalated("prd-lint", self.lint_failures, defects));
                        Phase::Terminal
                    } else {
                        Phase::Pm
                    }
                }
            }
        };
        Ok(())
    }
    fn add_record_spend(&mut self, record: &ProgramStageRecord) {
        self.model_spend_usd += record
            .model_invocations
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|item| item.cost_usd)
            .sum::<f64>();
    }
    pub fn finish(self) -> Result<ProgramEvidenceEnvelope, PlanningError> {
        if self.phase != Phase::Terminal {
            return Err(PlanningError::Validation(
                "workflow is not terminal".to_owned(),
            ));
        }
        let risk = self.risk.ok_or_else(|| {
            PlanningError::Validation("workflow has no classified risk".to_owned())
        })?;
        // Provenance pins the exact pm skill the run executed (its hash
        // lives in the versioned pm stage contract).
        let pm_skill = load_pm_contract(&self.invocation.contract_root)?
            .skill_ref
            .ok_or_else(|| {
                PlanningError::Contract("pm contract declares no skill_ref".to_owned())
            })?;
        let budget = self.program.budgets.cost_usd;
        let budget_utilization = if budget == 0.0 {
            0.0
        } else {
            self.model_spend_usd / budget
        };
        let assembled_at = Utc::now();
        let envelope = ProgramEvidenceEnvelope {
            schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
            request_id: self.program.id,
            provenance: Provenance {
                workflow_version: PROGRAM_WORKFLOW_VERSION.to_owned(),
                policy_version: POLICY_VERSION.to_owned(),
                skill_versions: Some(vec![pm_skill]),
                context_sources: Some(
                    ["repomap.v2", "source-context.v1"]
                        .iter()
                        .filter_map(|name| self.artifacts.get(*name).cloned())
                        .collect(),
                ),
                target_refs: Some(self.invocation.request.target_refs),
            },
            stages: self.stages,
            compensations: None,
            checks: None,
            policy: PolicyRecord {
                risk_tier: risk,
                tier_raised: None,
                decisions: self.decisions,
                exceptions: workflow::budget_overshoot_exceptions(
                    self.model_spend_usd,
                    budget,
                    budget_utilization,
                    assembled_at,
                ),
            },
            economics: Economics {
                model_cost_usd: self.model_spend_usd,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization,
            },
            approvals: None,
            consumptions: None,
            decisions: None,
            release: None,
            outcome: self.outcome.expect("terminal phase has outcome"),
        };
        let _ = validate_terminal_program_envelope(&envelope)?;
        Ok(envelope)
    }
}

pub fn validate_terminal_program_envelope(
    envelope: &ProgramEvidenceEnvelope,
) -> Result<Vec<u8>, PlanningError> {
    if envelope.provenance.workflow_version != PROGRAM_WORKFLOW_VERSION
        || envelope.provenance.policy_version != POLICY_VERSION
    {
        return Err(PlanningError::Validation(
            "incorrect workflow or policy version".to_owned(),
        ));
    }
    let bytes =
        serde_json::to_vec(envelope).map_err(|e| PlanningError::Validation(e.to_string()))?;
    evidence::validate_declared(&bytes).map_err(|e| PlanningError::Validation(e.to_string()))?;
    Ok(bytes)
}

pub async fn run_program_local<G: AccountedGatewayInvoker>(
    request: ProgramRequest,
    runtime: &TrustedRuntimeConfig,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    store: &ArtifactStore,
) -> Result<ProgramEvidenceEnvelope, PlanningError> {
    let request_id = RequestId::from_bytes(*request.request.id.as_bytes())
        .ok_or_else(|| PlanningError::Validation("request id is not UUIDv7".to_owned()))?;
    let request_ref = RequestReference::new(request_id, None);
    let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
    let mut machine = ProgramMachine::new(request, runtime)?;
    while let Some(stage_request) = machine.stage_request() {
        let response = match execute_program_stage(
            stage_request.clone(),
            gateway,
            telemetry,
            workflow_span.as_ref(),
            &request_ref,
            store,
        )
        .await
        {
            Ok(result) => ProgramStageExecutionResponse::Completed(result),
            Err(error) => ProgramStageExecutionResponse::Failed(
                program_failed_stage(&stage_request, error.to_string(), gateway.take_accounting())
                    .unwrap_or_else(|_| {
                        program_fallback_failed_stage(&stage_request, error.to_string())
                    }),
            ),
        };
        machine.apply_response(response)?;
    }
    machine.finish()
}

#[cfg(test)]
mod tests {
    use super::{
        NAMED_INVARIANTS_EXAMPLE, PRD_ARTIFACT, PROGRAM_WORKFLOW_VERSION, ProgramFailedStage,
        ProgramMachine, ProgramRequest, ProgramStageExecutionResponse, ProgramStageExecutionResult,
        assemble_authoritative_prd, canonicalize_budget_envelope, compiled_authority_instruction,
        load_pm_contract, prd_instruction, validate_terminal_program_envelope,
    };
    use crate::workflow::TrustedRuntimeConfig;
    use chrono::Utc;
    use contracts::prd_lint;
    use contracts::{
        OutcomeStatus, ProgramRequestEnvelope, ProgramStageName, ProgramStageRecord, StageKind,
        StageVerdict, VerdictKind,
    };
    use std::{collections::BTreeMap, path::PathBuf};
    use uuid::Uuid;

    fn program_envelope() -> ProgramRequestEnvelope {
        serde_json::from_value(serde_json::json!({
            "schema_version": "program-request.v0",
            "id": "01900000-0000-7000-8000-000000000311",
            "created_at": "2026-12-02T12:00:00Z",
            "type": "program",
            "requester": {"principal": "operator", "kind": "human"},
            "purpose": "Produce a PRD",
            "targets": [{"repo": "fixture/repo", "ref": "HEAD", "paths": ["docs/epics/epic.md"]}],
            "outcome": "A ratified PRD",
            "risk": {"tier": "T1", "reversibility": "reversible"},
            "authority": {"max_credential_ttl_seconds": 300},
            "budgets": {"wall_time_seconds": 3600, "cost_usd": 40.0},
            "execution_profile": {"plane_requirements": ["linux-container"]},
            "rollout_profile": "plan-only"
        }))
        .expect("typed program envelope")
    }

    fn machine(rejection_note: Option<&str>) -> ProgramMachine {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let runtime = TrustedRuntimeConfig {
            checkout_root: root.clone(),
            repository_root: root.clone(),
            contract_root: root.join("contracts/stages"),
            artifact_database_url: String::new(),
            local_publish_repository: None,
        };
        ProgramMachine::new(
            ProgramRequest {
                request: program_envelope(),
                target_refs: vec![
                    "fixture/repo@0123456789abcdef0123456789abcdef01234567".to_owned(),
                ],
                checkout_ref: "fixture".to_owned(),
                context_budget_bytes: 1_000_000,
                rejection_note: rejection_note.map(str::to_owned),
            },
            &runtime,
        )
        .expect("program machine")
    }

    fn digest(seed: u8) -> String {
        format!("sha256:{}", hex(seed))
    }

    fn hex(seed: u8) -> String {
        format!("{seed:02x}").repeat(32)
    }

    fn record(
        name: ProgramStageName,
        kind: StageKind,
        verdict_kind: VerdictKind,
        verdict: StageVerdict,
        defects: Option<Vec<String>>,
    ) -> ProgramStageRecord {
        let at = Utc::now();
        // Probabilistic stages must record their model invocation (frozen
        // evidence invariant shared with the planning workflow).
        let model_invocations = (kind == StageKind::Probabilistic).then(|| {
            vec![contracts::ModelInvocation {
                provider: "fixture".to_owned(),
                model: "scripted".to_owned(),
                input_tokens: 10,
                cached_input_tokens: None,
                output_tokens: 10,
                cost_usd: Some(0.25),
                accounting: contracts::Accounting::GatewayMetered,
                imputation_method: None,
            }]
        });
        ProgramStageRecord {
            stage_id: Uuid::parse_str("01900000-0000-7000-8000-000000000322").unwrap(),
            name,
            kind,
            verdict_kind,
            verdict,
            defects,
            started_at: at,
            ended_at: at,
            attempts: 1,
            format_repairs: None,
            execution_plane: None,
            artifacts: Some(vec![digest(0xaa)]),
            pre_invocation_failure: None,
            model_invocations,
        }
    }

    fn completed(result: ProgramStageExecutionResult) -> ProgramStageExecutionResponse {
        ProgramStageExecutionResponse::Completed(result)
    }

    fn intake_result() -> ProgramStageExecutionResult {
        ProgramStageExecutionResult {
            record: record(
                ProgramStageName::IntakeClassify,
                StageKind::Deterministic,
                VerdictKind::ReportOnly,
                StageVerdict::Report,
                None,
            ),
            artifacts: BTreeMap::from([("program-request.v0".to_owned(), digest(0x01))]),
            policy_decision: None,
            classified_risk: Some(contracts::RiskTier::T1),
            route_on_hold: None,
            max_loops: None,
        }
    }

    fn snapshot_result() -> ProgramStageExecutionResult {
        ProgramStageExecutionResult {
            record: record(
                ProgramStageName::ContextSnapshot,
                StageKind::Deterministic,
                VerdictKind::ReportOnly,
                StageVerdict::Report,
                None,
            ),
            artifacts: BTreeMap::from([
                ("repomap.v2".to_owned(), digest(0x02)),
                ("source-context.v1".to_owned(), digest(0x03)),
            ]),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: None,
            max_loops: None,
        }
    }

    fn pm_result() -> ProgramStageExecutionResult {
        ProgramStageExecutionResult {
            record: record(
                ProgramStageName::Pm,
                StageKind::Probabilistic,
                VerdictKind::ReportOnly,
                StageVerdict::Report,
                None,
            ),
            artifacts: BTreeMap::from([
                (PRD_ARTIFACT.to_owned(), digest(0x04)),
                ("plan.v1".to_owned(), digest(0x04)),
            ]),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: None,
            max_loops: None,
        }
    }

    fn critique_result(verdict: StageVerdict) -> ProgramStageExecutionResult {
        let defects = (verdict == StageVerdict::Hold)
            .then(|| vec!["DEFECT: the PRD lacks a rollout story".to_owned()]);
        ProgramStageExecutionResult {
            record: record(
                ProgramStageName::Critique,
                StageKind::Probabilistic,
                VerdictKind::GoHold,
                verdict,
                defects,
            ),
            artifacts: BTreeMap::new(),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: (verdict == StageVerdict::Hold).then_some(ProgramStageName::Revise),
            max_loops: Some(3),
        }
    }

    fn revise_result() -> ProgramStageExecutionResult {
        ProgramStageExecutionResult {
            record: record(
                ProgramStageName::Revise,
                StageKind::Probabilistic,
                VerdictKind::ReportOnly,
                StageVerdict::Report,
                None,
            ),
            artifacts: BTreeMap::from([
                (PRD_ARTIFACT.to_owned(), digest(0x05)),
                ("plan.v1".to_owned(), digest(0x05)),
            ]),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: None,
            max_loops: None,
        }
    }

    fn lint_result(verdict: StageVerdict) -> ProgramStageExecutionResult {
        let defects =
            (verdict == StageVerdict::Fail).then(|| vec!["PRD001: missing section".to_owned()]);
        ProgramStageExecutionResult {
            record: record(
                ProgramStageName::PrdLint,
                StageKind::Deterministic,
                VerdictKind::PassFail,
                verdict,
                defects.clone(),
            ),
            artifacts: BTreeMap::new(),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: (verdict == StageVerdict::Fail).then_some(ProgramStageName::Pm),
            max_loops: Some(2),
        }
    }

    /// AC3 (machine walk): intake → snapshot → pm → critique(GO) →
    /// prd-lint(PASS) terminates Pending and the terminal envelope validates
    /// with the program workflow version and the hash-pinned pm skill.
    #[test]
    fn happy_path_terminates_pending_and_validates() {
        let mut machine = machine(None);
        for result in [
            intake_result(),
            snapshot_result(),
            pm_result(),
            critique_result(StageVerdict::Go),
            lint_result(StageVerdict::Pass),
        ] {
            assert!(machine.stage_request().is_some());
            machine.apply_response(completed(result)).expect("applies");
        }
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
        assert_eq!(
            envelope.provenance.workflow_version,
            PROGRAM_WORKFLOW_VERSION
        );
        let skills = envelope.provenance.skill_versions.as_deref().unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].path, ".agent/workflows/pm.md");
        let names: Vec<&str> = envelope
            .stages
            .iter()
            .map(|stage| stage.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "intake-classify",
                "context-snapshot",
                "pm",
                "critique",
                "prd-lint"
            ]
        );
        assert_eq!(envelope.policy.risk_tier, contracts::RiskTier::T1);
        validate_terminal_program_envelope(&envelope).expect("declared validation");
    }

    /// The critique→revise loop: a HOLD routes to revise, revise re-enters
    /// critique, and a GO proceeds to the deterministic lint.
    #[test]
    fn critique_hold_routes_through_revise_then_proceeds() {
        let mut machine = machine(None);
        machine.stage_request();
        machine.apply_response(completed(intake_result())).unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(snapshot_result()))
            .unwrap();
        machine.stage_request();
        machine.apply_response(completed(pm_result())).unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Hold)))
            .unwrap();
        assert_eq!(machine.next_stage(), Some(ProgramStageName::Revise));
        machine.stage_request();
        machine.apply_response(completed(revise_result())).unwrap();
        assert_eq!(machine.next_stage(), Some(ProgramStageName::Critique));
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Go)))
            .unwrap();
        assert_eq!(machine.next_stage(), Some(ProgramStageName::PrdLint));
    }

    /// Bounded critique loop: exhausting max_loops escalates with the final
    /// critique defects, exactly like the planning workflow.
    #[test]
    fn critique_exhaustion_escalates_with_final_defects() {
        let mut machine = machine(None);
        machine.stage_request();
        machine.apply_response(completed(intake_result())).unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(snapshot_result()))
            .unwrap();
        machine.stage_request();
        machine.apply_response(completed(pm_result())).unwrap();
        for _ in 0..2 {
            if machine.next_stage() == Some(ProgramStageName::Revise) {
                machine.stage_request();
                machine.apply_response(completed(revise_result())).unwrap();
            }
            machine.stage_request();
            let mut hold = critique_result(StageVerdict::Hold);
            hold.max_loops = Some(2);
            machine.apply_response(completed(hold)).unwrap();
        }
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().expect("escalation");
        assert_eq!(escalation.gate, "critique");
        assert_eq!(escalation.iterations, 2);
        assert_eq!(
            escalation.defects,
            ["DEFECT: the PRD lacks a rollout story"]
        );
    }

    /// AC3: a prd-lint FAIL routes back to the pm stage once; a second FAIL
    /// exhausts the deterministic gate and escalates with the lint defects.
    #[test]
    fn prd_lint_failure_retries_pm_once_then_escalates() {
        let mut machine = machine(None);
        machine.stage_request();
        machine.apply_response(completed(intake_result())).unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(snapshot_result()))
            .unwrap();
        machine.stage_request();
        machine.apply_response(completed(pm_result())).unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Go)))
            .unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(lint_result(StageVerdict::Fail)))
            .unwrap();
        // First failure: bounded retry re-enters the authoring stage.
        assert_eq!(machine.next_stage(), Some(ProgramStageName::Pm));
        machine.stage_request();
        machine.apply_response(completed(pm_result())).unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Go)))
            .unwrap();
        machine.stage_request();
        machine
            .apply_response(completed(lint_result(StageVerdict::Fail)))
            .unwrap();
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().expect("escalation");
        assert_eq!(escalation.gate, "prd-lint");
        assert_eq!(escalation.iterations, 2);
        assert_eq!(escalation.defects, ["PRD001: missing section"]);
    }

    /// A failed stage abandons the run with the failure detail as a measure.
    #[test]
    fn stage_failure_abandons_the_run() {
        let mut machine = machine(None);
        machine.stage_request();
        machine
            .apply_response(ProgramStageExecutionResponse::Failed(ProgramFailedStage {
                record: record(
                    ProgramStageName::IntakeClassify,
                    StageKind::Deterministic,
                    VerdictKind::ReportOnly,
                    StageVerdict::Report,
                    None,
                ),
                detail: "pinned checkout is unreadable".to_owned(),
            }))
            .unwrap();
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Abandoned);
        assert_eq!(
            envelope.outcome.measures.as_deref(),
            Some(&["pinned checkout is unreadable".to_owned()][..])
        );
    }

    /// AC3 (rework input): a Gate P rejection note travels into every stage
    /// request so the pm prompt can include `rejection-note.v1`.
    #[test]
    fn rejection_note_travels_with_each_stage_request() {
        let mut machine = machine(Some("The PRD must address migration risk."));
        let request = machine.stage_request().expect("intake request");
        assert_eq!(
            request.rejection_note.as_deref(),
            Some("The PRD must address migration risk.")
        );
    }

    /// The versioned pm skill is pinned by content hash in the stage
    /// contract and the deterministic PRD instruction names the lint
    /// obligations the prd-lint stage enforces.
    #[test]
    fn pm_contract_pins_the_skill_and_instruction_states_the_contract() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contracts/stages");
        let contract = load_pm_contract(&root).expect("pm contract loads");
        let skill = contract.skill_ref.expect("skill_ref pinned");
        assert_eq!(skill.path, ".agent/workflows/pm.md");
        assert!(skill.content_hash.starts_with("sha256:"));
        let instruction = prd_instruction(40.0);
        for needle in [
            "requirements document, not an implementation plan",
            "exact deliverable-path lists",
            "Feature Requirements",
            prd_lint::NAMED_INVARIANTS_MARKER,
            NAMED_INVARIANTS_EXAMPLE,
            "Executive Summary",
            "Budget envelope: $40.00 USD",
        ] {
            assert!(instruction.contains(needle), "instruction misses {needle}");
        }
    }

    #[test]
    fn budget_metadata_is_canonicalized_after_probabilistic_rewrites() {
        let rewritten = canonicalize_budget_envelope(
            "# Product PRD\n\nBudget envelope: $75.00 USD\n\n## Executive Summary\nText\n",
            5.0,
        );
        assert_eq!(
            rewritten,
            "# Product PRD\nBudget envelope: $5.00 USD\n\n## Executive Summary\nText\n"
        );
        assert_eq!(rewritten.matches("Budget envelope:").count(), 1);
    }

    #[test]
    fn authoritative_assembly_replaces_model_requirements_with_epic_output() {
        let compiled_instruction = compiled_authority_instruction();
        assert!(compiled_instruction.contains("binary-acceptance obligation is satisfied"));
        assert!(compiled_instruction.contains("Do not HOLD for their absence"));
        let epic = "# Epic\n\n\
                    ## Critical product statements\n\n\
                    - **P0-01 — Readiness first:** capture starts only after readiness.\n\n\
                    ## Invariants\n\n\
                    - **INV-01:** capture permission requires readiness.\n\n\
                    ## Acceptance criteria and traceability\n\n\
                    - **AC-01 [P0-01, INV-01]:** no capture occurs before readiness.\n";
        let authority = prd_lint::render_epic_authority(epic)
            .expect("epic compiles")
            .expect("authority exists");
        let model = "# PRD\n\n## Executive Summary\nSummary.\n\n## Problem Statement\nProblem.\n\n## User Personas\nPersona.\n\n## User Journeys\nJourney.\n\n## Feature Requirements\n- P0: model-invented requirement.\n- [ ] model-invented criterion.\n\n```verdict\nREPORT\n```\n";
        let assembled = assemble_authoritative_prd(model, 5.0, Some(&authority));
        assert!(!assembled.contains("model-invented"));
        assert!(assembled.contains(epic.trim_end()));
        assert!(assembled.trim_end().ends_with("```"));
        assert_eq!(
            prd_lint::lint_prd_with_epic(&assembled, 5.0, epic),
            Vec::new()
        );
    }

    /// MAMBO-3-62: the authoring contract documents the named-invariant
    /// convention, and its worked example is itself conforming — dropped
    /// into a PRD that carries the two requirement lines it cites, the
    /// deterministic lint finds nothing and both invariants parse.
    #[test]
    fn the_authoring_contracts_worked_invariant_example_lints_clean() {
        let instruction = prd_instruction(40.0);
        assert!(instruction.contains(prd_lint::NAMED_INVARIANTS_MARKER));
        assert!(instruction.contains(NAMED_INVARIANTS_EXAMPLE));
        let prd = format!(
            "## Executive Summary\nA refund service.\n\n\
             ## Problem Statement\nRefunds are manual.\n\n\
             ## User Personas\n- Operator: issues refunds.\n\n\
             ## User Journeys\n1. Operator refunds an order.\n\n\
             ## Feature Requirements\n\
             - P0: Issue refunds\n\
             - [ ] A refunded order shows a single refund record.\n\
             - P0: Drain the order queue\n\
             - [ ] Every queued order reaches a terminal outcome.\n\n\
             Budget envelope: $40.00 USD\n\n\
             {NAMED_INVARIANTS_EXAMPLE}\n"
        );
        assert_eq!(prd_lint::lint_prd(&prd, 40.0), Vec::new());
        let invariants = prd_lint::named_invariants(&prd).expect("block declared");
        assert_eq!(
            invariants
                .iter()
                .map(|invariant| invariant.id.as_str())
                .collect::<Vec<_>>(),
            vec!["INV-1", "INV-2"]
        );
        assert_eq!(
            prd_lint::named_invariants_record(&prd),
            "NAMED INVARIANTS: 2 declared (INV-1, INV-2)."
        );
    }
}
