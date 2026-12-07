//! Decomposition-run workflow (SALSA-3-35, ADR-0012 §Decision items 3-4):
//! after Gate P ratifies the PRD, this run turns ratified intent into
//! machine-checkable work. An architecture stage consumes the epic and the
//! ratified PRD through the hash-pinned `architect` skill, the frozen
//! critique → revise loop reviews the spec, and a decomposition stage
//! consumes the spec and the PRD through the hash-pinned `tickets` skill,
//! emitting one CAS artifact tree: ticket files each conformant to the
//! frozen TKT001…TKT011 rule table plus a `program-dag.v0` manifest. The
//! decomposition stage lints its own output inside the stage loop and
//! feeds violations back as revise context with bounded retries, so it
//! never emits an artifact the Gate D machine half would refuse.
//!
//! The run shares the program evidence chain: its terminal record is an
//! `evidence-envelope.v0` document (the frozen planning vocabulary carries
//! `architect` and `tickets` stage names; the frozen `program-evidence.v0`
//! vocabulary does not), appended through the same latest-idempotent
//! program append the Gate P narrations use.

use crate::workflow::{
    self, CaptureEmitter, MEDIA_TYPE_JSON, MEDIA_TYPE_MARKDOWN, MEDIA_TYPE_PLAIN, PlanningError,
    PlanningRequest, ResolvedPlanningInvocation, StageExecutionRequest, TrustedRuntimeConfig,
    compute_probabilistic_stage, deterministic_report, escalated, execution_stage_id,
    failing_verdict, load_contract, pending, put_bytes, put_json, record, substitute_inputs,
};
use artifact_store::ArtifactStore;
use chrono::Utc;
use contracts::{
    EVIDENCE_SCHEMA_VERSION, Economics, EvidenceEnvelope, EvidenceOutcome, OutcomeStatus,
    PolicyDecision, PolicyDecisionValue, PolicyRecord, ProgramRequestEnvelope, Provenance,
    RiskTier, StageContract, StageInput, StageKind, StageName, StageRecord, StageVerdict,
    VerdictKind, prd_lint,
    program_dag::{self, PROGRAM_DAG_SCHEMA_VERSION, ProgramDagManifest},
    ticket_lint,
};
use evidence::telemetry::{
    RequestId, RequestReference, SpanScope, StageId, StageReference, Telemetry,
};
use policy::{POLICY_VERSION, WorkflowType, evaluate};
use serde::{Deserialize, Serialize};
use stage_runner::{
    AccountedGatewayInvoker, GatewayAccounting, GatewayInvoker, GatewayReply, InvocationFailure,
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Workflow version pinned by the decomposition run's terminal envelope.
pub const DECOMPOSITION_WORKFLOW_VERSION: &str = "program-decomposition.v1";
/// Logical artifact carrying the architecture spec; the frozen critique
/// and revise contracts review it under their `plan.v1` input handle.
pub const ARCHITECTURE_SPEC_ARTIFACT: &str = "architecture-spec.v1";
/// Logical artifact carrying the decomposition tree index: a JSON map
/// from tree path to the CAS reference of that file's bytes.
pub const DECOMPOSITION_TREE_ARTIFACT: &str = "decomposition-tree.v1";
/// Path of the DAG manifest within the decomposition artifact tree.
pub const DAG_MANIFEST_PATH: &str = "program-dag.json";
/// Escalation gate recorded when the self-lint loop exhausts its retries.
pub const DECOMPOSITION_LINT_GATE: &str = "decomposition-lint";
/// Bounded self-lint attempts: one authoring pass plus two lint-driven
/// rework passes, mirroring the bounded-rework posture of Gate P.
pub const SELF_LINT_MAX_ATTEMPTS: u32 = 3;
/// Sentinel satisfying the frozen tickets contract's happy-gate input: on
/// the decomposition run the human gate already happened at Gate P.
const GATE_P_RATIFIED_SENTINEL: &str = "GATE P RATIFIED: the ratified-prd input was approved by human verdict at Gate P; \
     no separate plan gate exists on the decomposition run.";

/// Durable, caller-supplied decomposition-run data (stable references
/// only), dispatched by `salsa approve prd` after the ratified PRD's
/// approval is consumed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecompositionRequest {
    pub request: ProgramRequestEnvelope,
    pub target_refs: Vec<String>,
    pub checkout_ref: String,
    pub context_budget_bytes: usize,
    /// CAS digest of the ratified PRD (the Gate P approval's
    /// `approved_digest`).
    pub prd_ref: String,
    /// Model spend already accrued on this program chain by the PRD runs;
    /// the decomposition stages respect the one epic envelope.
    pub prior_model_spend_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecompositionStageExecutionRequest {
    pub invocation: ResolvedPlanningInvocation,
    pub program: ProgramRequestEnvelope,
    pub prd_ref: String,
    pub name: StageName,
    pub sequence: u32,
    pub artifacts: BTreeMap<String, String>,
    pub risk_tier: Option<RiskTier>,
    pub prior_model_spend_usd: f64,
}

/// Self-lint exhaustion report: the stage ran out of bounded retries
/// without producing a tree the linter and DAG validation accept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfLintExhaustion {
    pub iterations: u32,
    pub defects: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecompositionStageExecutionResult {
    pub record: StageRecord,
    pub artifacts: BTreeMap<String, String>,
    pub policy_decision: Option<PolicyDecision>,
    pub classified_risk: Option<RiskTier>,
    pub route_on_hold: Option<StageName>,
    pub max_loops: Option<u8>,
    /// Set only by the decomposition stage when self-lint retries are
    /// exhausted: the machine escalates instead of emitting.
    pub self_lint_exhaustion: Option<SelfLintExhaustion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecompositionFailedStage {
    pub record: StageRecord,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DecompositionStageExecutionResponse {
    Completed(Box<DecompositionStageExecutionResult>),
    Failed(DecompositionFailedStage),
}

/// Program-scoped ticket id namespace, derived deterministically from the
/// program id so re-dispatch reproduces the same ids. The frozen TKT001
/// title grammar admits `MAMBO-<digits>-<digits>`, so the namespace is
/// the `MAMBO-<digits>` prefix and tickets append their own ordinal.
#[must_use]
pub fn ticket_namespace(program_id: Uuid) -> String {
    let bytes = program_id.as_bytes();
    let tail = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    format!("MAMBO-{}", tail % 100_000)
}

/// Appends a deterministic instruction to each prompt while delegating
/// accounting untouched (the pm stage's instruction invoker pattern).
struct InstructionInvoker<'a, G> {
    inner: &'a mut G,
    instruction: String,
}
impl<G: GatewayInvoker> GatewayInvoker for InstructionInvoker<'_, G> {
    fn invoke(&mut self, prompt: &str) -> Result<GatewayReply, InvocationFailure> {
        self.inner.invoke(&format!("{prompt}{}", self.instruction))
    }
}
impl<G: AccountedGatewayInvoker> AccountedGatewayInvoker for InstructionInvoker<'_, G> {
    fn take_accounting(&mut self) -> GatewayAccounting {
        self.inner.take_accounting()
    }
}

/// The deterministic architecture spec contract appended to every
/// architecture-stage prompt: the hash-pinned architect skill describes
/// the planning craft, and this instruction communicates the program-run
/// obligations the critique loop and the decomposition stage rely on.
#[must_use]
pub fn architecture_instruction() -> String {
    "\n\nARCHITECTURE SPEC CONTRACT (decomposition run): the ratified-prd input is \
     the normative statement of what to build; the epic-brief input is context. \
     Produce one markdown architecture spec containing each of these sections as \
     a markdown heading: Component Boundaries, Contracts, Data Flows, Risks, \
     Build Order Rationale. The Build Order Rationale MUST state an explicit \
     build order over the components and justify it; the decomposition stage \
     derives its ticket dependency edges from that order."
        .to_owned()
}

/// The deterministic decomposition output contract appended to every
/// decomposition-stage prompt. It communicates byte-exactly what the
/// in-stage self-lint enforces: the file-block emission grammar, the
/// frozen ticket template obligations, and the `program-dag.v0` manifest
/// shape with its structural rules.
#[must_use]
pub fn decomposition_instruction(
    namespace: &str,
    envelope_budget_usd: f64,
    p0_requirements: &[String],
    violations: Option<&str>,
) -> String {
    let p0_block = if p0_requirements.is_empty() {
        "(the ratified PRD declares no P0 requirement lines)".to_owned()
    } else {
        p0_requirements.join("\n")
    };
    let mut instruction = format!(
        "\n\nDECOMPOSITION OUTPUT CONTRACT (deterministic; enforced byte-exactly by \
         the in-stage self-lint before anything is emitted):\n\
         - Emit the complete artifact tree as file blocks, nothing else between \
         blocks. Each block has the exact form:\n\
         ===FILE: <path>===\n\
         <file content>\n\
         ===END FILE===\n\
         - Emit one ticket file per work item at path `tickets/<id>.md`, with ids \
         `{namespace}-01`, `{namespace}-02`, and so on. Emit at least two tickets \
         when the architecture spec names more than one component.\n\
         - Every ticket MUST satisfy the frozen ticket template: an H1 title line \
         of the exact form `# <id> — <title>`; a metadata block carrying \
         **Sprint:**, **Priority:**, **Effort:**, and **Status:** PROPOSED; \
         exactly one **Depends on:** line naming its dependency ticket ids or \
         `none`; exactly one **Spec basis:** line; the numbered sections \
         `## 1. Why`, `## 2. Required change`, `## 3. Acceptance criteria`, \
         `## 4. Out of scope`, `## 5. Permitted new dependencies`, \
         `## 6. Live seams` in that order; at least one `- [ ]` checkbox in the \
         acceptance criteria; a non-empty out-of-scope section; a Live seams \
         section pairing every boundary the ticket's offline tests stub \
         (external APIs, realtime channels, auth/keys, production-build \
         behavior) with the scripted live check that covers it, or stating \
         `None.` followed by a one-sentence justification when the ticket has \
         no stubbed external seam.\n\
         - Emit the DAG manifest at path `{DAG_MANIFEST_PATH}` as JSON with \
         exactly these fields: schema_version (\"{PROGRAM_DAG_SCHEMA_VERSION}\"), \
         ticket_namespace (\"{namespace}\"), tickets (array of objects with id, \
         path, title, risk_tier, budget_usd), edges (array of objects with from, \
         to; `from` depends on `to`), p0_coverage (object mapping each P0 \
         requirement line, byte-exact as listed below, to an array of covering \
         ticket ids).\n\
         - The dependency edges MUST be acyclic and MUST only name declared \
         ticket ids. Every ticket's **Depends on:** line MUST agree with the \
         manifest edges.\n\
         - Each ticket's budget_usd MUST be positive and the sum over all \
         tickets MUST NOT exceed the epic envelope of ${envelope_budget_usd:.2}.\n\
         - Every P0 requirement line below MUST map to at least one ticket in \
         p0_coverage, keyed byte-exactly:\n{p0_block}"
    );
    if let Some(violations) = violations {
        instruction.push_str(
            "\n\nSELF-LINT REWORK: the previous emission was refused by the \
             deterministic linter. Correct every violation below and re-emit the \
             COMPLETE artifact tree (all file blocks, not a diff):\n",
        );
        instruction.push_str(violations);
    }
    instruction
}

/// One parsed decomposition artifact tree: path to file content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecompositionTree {
    pub files: BTreeMap<String, String>,
}

/// Serialized tree index stored in CAS: path to the CAS reference of the
/// file's exact bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecompositionTreeIndex {
    pub schema_version: String,
    pub files: BTreeMap<String, String>,
}

/// Declared schema version of the decomposition tree index artifact.
pub const DECOMPOSITION_TREE_SCHEMA_VERSION: &str = "decomposition-tree.v1";

/// Parses the file-block emission grammar. Returns the parsed tree or the
/// grammar violations, rendered in the same actionable shape the lint
/// violations use.
pub fn parse_tree(output: &str) -> Result<DecompositionTree, Vec<String>> {
    let mut files = BTreeMap::new();
    let mut violations = Vec::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("===FILE: ") {
            let Some(path) = rest.strip_suffix("===") else {
                violations.push(format!("TREE: malformed file-block opener: {line}"));
                continue;
            };
            if current.is_some() {
                violations.push(format!(
                    "TREE: file block {path} opens before the previous block ends"
                ));
                continue;
            }
            current = Some((path.trim().to_owned(), Vec::new()));
        } else if line.trim_end() == "===END FILE===" {
            match current.take() {
                Some((path, lines)) => {
                    let mut content = lines.join("\n");
                    content.push('\n');
                    if files.insert(path.clone(), content).is_some() {
                        violations.push(format!("TREE: duplicate file path {path}"));
                    }
                }
                None => violations.push("TREE: ===END FILE=== without an open block".to_owned()),
            }
        } else if let Some((_, lines)) = current.as_mut() {
            lines.push(line);
        }
    }
    if let Some((path, _)) = current {
        violations.push(format!("TREE: file block {path} is never closed"));
    }
    if files.is_empty() {
        violations.push("TREE: output contains no file blocks".to_owned());
    }
    if violations.is_empty() {
        Ok(DecompositionTree { files })
    } else {
        Err(violations)
    }
}

/// The in-stage self-lint (ADR-0012: the generation side runs the same
/// deterministic checks the Gate D machine half will): parses the tree,
/// lints every ticket with the frozen rule table, parses and structurally
/// validates the `program-dag.v0` manifest, and cross-checks the manifest
/// against the tree. Returns the parsed tree and manifest when clean.
pub fn lint_decomposition_output(
    output: &str,
    namespace: &str,
    envelope_budget_usd: f64,
    p0_requirements: &[String],
) -> Result<(DecompositionTree, ProgramDagManifest), Vec<String>> {
    let tree = parse_tree(output)?;
    let mut violations = Vec::new();
    let manifest = match tree.files.get(DAG_MANIFEST_PATH) {
        Some(content) => match serde_json::from_str::<ProgramDagManifest>(content) {
            Ok(manifest) => Some(manifest),
            Err(error) => {
                violations.push(format!(
                    "{DAG_MANIFEST_PATH}: invalid program-dag manifest: {error}"
                ));
                None
            }
        },
        None => {
            violations.push(format!("TREE: manifest {DAG_MANIFEST_PATH} is missing"));
            None
        }
    };
    if let Some(manifest) = &manifest {
        for violation in program_dag::validate_dag(manifest, envelope_budget_usd, p0_requirements) {
            violations.push(format!(
                "{DAG_MANIFEST_PATH}: {} {}",
                violation.rule, violation.message
            ));
        }
        if manifest.ticket_namespace != namespace {
            violations.push(format!(
                "{DAG_MANIFEST_PATH}: ticket_namespace is {:?}, expected {namespace:?}",
                manifest.ticket_namespace
            ));
        }
        let declared: BTreeSet<&str> = manifest
            .tickets
            .iter()
            .map(|ticket| ticket.path.as_str())
            .collect();
        for ticket in &manifest.tickets {
            match tree.files.get(&ticket.path) {
                None => violations.push(format!(
                    "{DAG_MANIFEST_PATH}: ticket {} declares missing file {}",
                    ticket.id, ticket.path
                )),
                Some(content) => {
                    let expected_title = format!("# {} — ", ticket.id);
                    if !content
                        .lines()
                        .next()
                        .unwrap_or("")
                        .starts_with(&expected_title)
                    {
                        violations.push(format!(
                            "{}: H1 line does not open with `{expected_title}`",
                            ticket.path
                        ));
                    }
                }
            }
        }
        for path in tree.files.keys() {
            if path != DAG_MANIFEST_PATH && !declared.contains(path.as_str()) {
                violations.push(format!(
                    "{DAG_MANIFEST_PATH}: tree file {path} is not declared by any ticket"
                ));
            }
        }
    }
    for (path, content) in &tree.files {
        if path == DAG_MANIFEST_PATH {
            continue;
        }
        for violation in ticket_lint::lint_ticket(content) {
            violations.push(format!(
                "{path}:{}:{} {} {} Remedy: {}",
                violation.line,
                violation.column,
                violation.rule,
                violation.message,
                violation.remedy
            ));
        }
    }
    match manifest {
        Some(manifest) if violations.is_empty() => Ok((tree, manifest)),
        _ => Err(violations),
    }
}

/// Builds the planning-shaped view of a decomposition stage request so the
/// shared stages (context snapshot, critique, revise) execute through the
/// frozen planning machinery unchanged.
fn planning_view(request: &DecompositionStageExecutionRequest) -> StageExecutionRequest {
    StageExecutionRequest {
        invocation: request.invocation.clone(),
        name: request.name,
        sequence: request.sequence,
        artifacts: request.artifacts.clone(),
        risk_tier: request.risk_tier,
        prior_model_spend_usd: request.prior_model_spend_usd,
    }
}

pub async fn execute_decomposition_stage<G: AccountedGatewayInvoker>(
    request: DecompositionStageExecutionRequest,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<DecompositionStageExecutionResult, PlanningError> {
    match request.name {
        StageName::ContextSnapshot | StageName::Critique | StageName::Revise => {
            let name = request.name;
            let result = workflow::execute_stage(
                planning_view(&request),
                gateway,
                telemetry,
                workflow_span,
                request_ref,
                store,
            )
            .await?;
            let mut artifacts = result.artifacts;
            // The frozen revise contract emits `plan.v1`; on the
            // decomposition run that document is the architecture spec, so
            // the logical spec handle follows every revision.
            if name == StageName::Revise
                && let Some(plan_ref) = artifacts.get("plan.v1").cloned()
            {
                artifacts.insert(ARCHITECTURE_SPEC_ARTIFACT.to_owned(), plan_ref);
            }
            Ok(DecompositionStageExecutionResult {
                record: result.record,
                artifacts,
                policy_decision: result.policy_decision,
                classified_risk: result.classified_risk,
                route_on_hold: result.route_on_hold,
                max_loops: result.max_loops,
                self_lint_exhaustion: None,
            })
        }
        StageName::IntakeClassify => {
            execute_decomposition_seed(request, telemetry, workflow_span, request_ref, store).await
        }
        StageName::Architect => {
            execute_architecture_stage(
                request,
                gateway,
                telemetry,
                workflow_span,
                request_ref,
                store,
            )
            .await
        }
        StageName::Tickets => {
            execute_tickets_stage(
                request,
                gateway,
                telemetry,
                workflow_span,
                request_ref,
                store,
            )
            .await
        }
        other => Err(PlanningError::Validation(format!(
            "{} is not a decomposition-run stage",
            other.as_str()
        ))),
    }
}

/// Deterministic seed stage (recorded under the frozen `intake-classify`
/// name, as on the PRD runs): re-classifies the program targets, pins the
/// verbatim program envelope and the derived plan-envelope view, loads the
/// epic brief from the pinned checkout, verifies the ratified PRD exists
/// in CAS, and seeds the Gate P ratification sentinel the frozen tickets
/// contract consumes as its happy-gate input.
async fn execute_decomposition_seed(
    request: DecompositionStageExecutionRequest,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<DecompositionStageExecutionResult, PlanningError> {
    let mut contract = load_contract(&request.invocation.contract_root, StageName::IntakeClassify)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    let mut artifacts = request.artifacts;
    let classification = intake::classify_landed_program_request_with_root(
        &request.program.targets,
        &request.invocation.repository_root,
    )?;
    let program_ref = put_json(store, &request.program).await?;
    artifacts.insert("program-request.v0".to_owned(), program_ref.clone());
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
    let epic = std::fs::read_to_string(request.invocation.pinned_checkout.join(epic_path))
        .map_err(|e| {
            PlanningError::Validation(format!("epic brief {epic_path} unreadable: {e}"))
        })?;
    artifacts.insert(
        "epic-brief.v1".to_owned(),
        put_bytes(store, epic.as_bytes(), MEDIA_TYPE_MARKDOWN).await?,
    );
    // The ratified PRD must already live in CAS under the digest Gate P
    // approved; a missing artifact fails the run closed.
    store
        .get(&request.prd_ref)
        .await?
        .ok_or_else(|| PlanningError::MissingArtifact(request.prd_ref.clone()))?;
    artifacts.insert("prd.v1".to_owned(), request.prd_ref.clone());
    artifacts.insert(
        "happy-gate.v1".to_owned(),
        put_bytes(store, GATE_P_RATIFIED_SENTINEL.as_bytes(), MEDIA_TYPE_PLAIN).await?,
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
    let now = Utc::now();
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);
    let planning_record = record(
        &contract,
        deterministic_report(StageVerdict::Pass),
        vec![program_ref, risk_ref],
        Vec::new(),
        Vec::new(),
        now,
        None,
    );
    Ok(DecompositionStageExecutionResult {
        record: planning_record,
        artifacts,
        policy_decision: Some(decision),
        classified_risk: Some(classification.tier),
        route_on_hold: None,
        max_loops: None,
        self_lint_exhaustion: None,
    })
}

async fn execute_architecture_stage<G: AccountedGatewayInvoker>(
    request: DecompositionStageExecutionRequest,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<DecompositionStageExecutionResult, PlanningError> {
    let mut contract = load_contract(&request.invocation.contract_root, StageName::Architect)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    // The decomposition run's architecture stage consumes the epic and the
    // ratified PRD (ADR-0012 §Decision item 3); they join the versioned
    // contract's inputs for this execution so the staged-input machinery
    // materializes and prompts them like every other input.
    push_input(&mut contract, "ratified-prd", "prd.v1");
    push_input(&mut contract, "epic-brief", "epic-brief.v1");
    let mut artifacts = request.artifacts;
    substitute_inputs(&mut contract, &artifacts)?;
    let risk = request.risk_tier.ok_or_else(|| {
        PlanningError::Validation("architecture stage has no classified risk".to_owned())
    })?;
    let decision = Some(
        evaluate(
            WorkflowType::PlanningLoop,
            risk,
            StageName::Architect,
            Utc::now(),
        )
        .map_err(|e| PlanningError::Contract(e.to_string()))?,
    );
    let mut emitter = CaptureEmitter::default();
    let staged = workflow::StagedInputs::materialize(store, &contract).await?;
    let config = staged.runner_config(&request.invocation.repository_root);
    let mut invoker = InstructionInvoker {
        inner: gateway,
        instruction: architecture_instruction(),
    };
    let accounted = compute_probabilistic_stage(&config, &contract, &mut invoker, &mut emitter)?;
    drop(staged);
    if accounted.report.taxonomy == Some(stage_runner::FailureTaxonomy::BudgetDailyCeiling) {
        return Err(PlanningError::DailyCeiling);
    }
    let output = accounted
        .output
        .ok_or_else(|| PlanningError::Validation("architecture stage has no output".to_owned()))?;
    let output_ref = put_bytes(store, output.as_bytes(), MEDIA_TYPE_MARKDOWN).await?;
    // The one spec document maps to its own logical handle and to the
    // planning-loop handle the frozen critique/revise contracts consume.
    for logical in &contract.expected_outputs {
        artifacts.insert(logical.clone(), output_ref.clone());
    }
    artifacts.insert(ARCHITECTURE_SPEC_ARTIFACT.to_owned(), output_ref.clone());
    let now = Utc::now();
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);
    let defects = workflow::named_defects(&output);
    let planning_record = record(
        &contract,
        accounted.report,
        vec![output_ref],
        defects,
        accounted.model_invocations,
        now,
        None,
    );
    Ok(DecompositionStageExecutionResult {
        record: planning_record,
        artifacts,
        policy_decision: decision,
        classified_risk: None,
        route_on_hold: None,
        max_loops: None,
        self_lint_exhaustion: None,
    })
}

/// The decomposition (tickets) stage with the in-stage self-lint loop:
/// invoke, lint the emitted tree, and on violations re-invoke with the
/// violations as revise context, bounded by [`SELF_LINT_MAX_ATTEMPTS`];
/// exhaustion reports an escalation instead of emitting a refusable tree.
async fn execute_tickets_stage<G: AccountedGatewayInvoker>(
    request: DecompositionStageExecutionRequest,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<DecompositionStageExecutionResult, PlanningError> {
    let mut contract = load_contract(&request.invocation.contract_root, StageName::Tickets)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    // The ratified PRD joins the spec as a decomposition input: the
    // traceability map must cover its P0 requirements.
    push_input(&mut contract, "ratified-prd", "prd.v1");
    let mut artifacts = request.artifacts;
    substitute_inputs(&mut contract, &artifacts)?;
    let risk = request.risk_tier.ok_or_else(|| {
        PlanningError::Validation("decomposition stage has no classified risk".to_owned())
    })?;
    let decision = Some(
        evaluate(
            WorkflowType::PlanningLoop,
            risk,
            StageName::Tickets,
            Utc::now(),
        )
        .map_err(|e| PlanningError::Contract(e.to_string()))?,
    );
    let prd_bytes = store
        .get(&request.prd_ref)
        .await?
        .ok_or_else(|| PlanningError::MissingArtifact(request.prd_ref.clone()))?;
    let prd = String::from_utf8(prd_bytes.content)
        .map_err(|_| PlanningError::Validation("ratified PRD is not UTF-8".to_owned()))?;
    let p0_requirements = prd_lint::p0_requirements(&prd);
    let namespace = ticket_namespace(request.program.id);
    let envelope_budget_usd = request.program.budgets.cost_usd;
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);

    let mut iterations = 0_u32;
    let mut violations_context: Option<String> = None;
    let mut all_invocations = Vec::new();
    let mut attempts_total = 0_u64;
    let mut repairs_total = 0_u64;
    loop {
        iterations += 1;
        let mut emitter = CaptureEmitter::default();
        let staged = workflow::StagedInputs::materialize(store, &contract).await?;
        let config = staged.runner_config(&request.invocation.repository_root);
        let mut invoker = InstructionInvoker {
            inner: gateway,
            instruction: decomposition_instruction(
                &namespace,
                envelope_budget_usd,
                &p0_requirements,
                violations_context.as_deref(),
            ),
        };
        let accounted =
            compute_probabilistic_stage(&config, &contract, &mut invoker, &mut emitter)?;
        drop(staged);
        if accounted.report.taxonomy == Some(stage_runner::FailureTaxonomy::BudgetDailyCeiling) {
            return Err(PlanningError::DailyCeiling);
        }
        let mut report = accounted.report;
        attempts_total += report.attempts;
        repairs_total += report.format_repairs;
        all_invocations.extend(accounted.model_invocations);
        let output = accounted.output.ok_or_else(|| {
            PlanningError::Validation("decomposition stage has no output".to_owned())
        })?;
        match lint_decomposition_output(&output, &namespace, envelope_budget_usd, &p0_requirements)
        {
            Ok((tree, _manifest)) => {
                let mut file_refs = BTreeMap::new();
                for (path, content) in &tree.files {
                    let media_type = if path.ends_with(".json") {
                        MEDIA_TYPE_JSON
                    } else {
                        MEDIA_TYPE_MARKDOWN
                    };
                    file_refs.insert(
                        path.clone(),
                        put_bytes(store, content.as_bytes(), media_type).await?,
                    );
                }
                let index = DecompositionTreeIndex {
                    schema_version: DECOMPOSITION_TREE_SCHEMA_VERSION.to_owned(),
                    files: file_refs.clone(),
                };
                let tree_ref = put_json(store, &index).await?;
                for logical in &contract.expected_outputs {
                    artifacts.insert(logical.clone(), tree_ref.clone());
                }
                artifacts.insert(DECOMPOSITION_TREE_ARTIFACT.to_owned(), tree_ref.clone());
                report.attempts = attempts_total;
                report.format_repairs = repairs_total;
                let mut recorded = vec![tree_ref];
                recorded.extend(file_refs.into_values());
                let planning_record = record(
                    &contract,
                    report,
                    recorded,
                    Vec::new(),
                    all_invocations,
                    Utc::now(),
                    None,
                );
                return Ok(DecompositionStageExecutionResult {
                    record: planning_record,
                    artifacts,
                    policy_decision: decision,
                    classified_risk: None,
                    route_on_hold: None,
                    max_loops: None,
                    self_lint_exhaustion: None,
                });
            }
            Err(violations) => {
                if iterations >= SELF_LINT_MAX_ATTEMPTS {
                    // Exhaustion: record the final refusal with its defects;
                    // nothing refusable reaches the artifact map.
                    report.attempts = attempts_total;
                    report.format_repairs = repairs_total;
                    let planning_record = record(
                        &contract,
                        report,
                        Vec::new(),
                        violations.clone(),
                        all_invocations,
                        Utc::now(),
                        None,
                    );
                    return Ok(DecompositionStageExecutionResult {
                        record: planning_record,
                        artifacts,
                        policy_decision: decision,
                        classified_risk: None,
                        route_on_hold: None,
                        max_loops: None,
                        self_lint_exhaustion: Some(SelfLintExhaustion {
                            iterations,
                            defects: violations,
                        }),
                    });
                }
                violations_context = Some(violations.join("\n"));
            }
        }
    }
}

fn push_input(contract: &mut StageContract, name: &str, artifact_ref: &str) {
    contract.inputs.push(StageInput {
        name: name.to_owned(),
        artifact_ref: artifact_ref.to_owned(),
    });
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

pub fn decomposition_failed_stage(
    request: &DecompositionStageExecutionRequest,
    detail: String,
    accounting: GatewayAccounting,
) -> Result<DecompositionFailedStage, PlanningError> {
    let mut contract = load_contract(&request.invocation.contract_root, request.name)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    let verdict = failing_verdict(contract.verdict_spec.kind);
    let now = Utc::now();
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
        Vec::new(),
        vec![detail.clone()],
        accounting.model_invocations,
        now,
        pre_failure,
    );
    Ok(DecompositionFailedStage {
        record: planning_record,
        detail,
    })
}

pub fn decomposition_fallback_failed_stage(
    request: &DecompositionStageExecutionRequest,
    detail: String,
) -> DecompositionFailedStage {
    let deterministic = matches!(
        request.name,
        StageName::IntakeClassify | StageName::ContextSnapshot
    );
    let verdict_kind = match request.name {
        StageName::IntakeClassify | StageName::ContextSnapshot => VerdictKind::PassFail,
        StageName::Critique => VerdictKind::GoHold,
        _ => VerdictKind::ReportOnly,
    };
    let now = Utc::now();
    DecompositionFailedStage {
        record: StageRecord {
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
            started_at: now,
            ended_at: now,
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
    Seed,
    Snapshot,
    Architecture,
    Critique,
    Revise,
    Decomposition,
    Terminal,
}

pub struct DecompositionMachine {
    invocation: ResolvedPlanningInvocation,
    program: ProgramRequestEnvelope,
    prd_ref: String,
    phase: Phase,
    sequence: u32,
    risk: Option<RiskTier>,
    artifacts: BTreeMap<String, String>,
    stages: Vec<StageRecord>,
    decisions: Vec<PolicyDecision>,
    critique_holds: u32,
    final_critique_defects: Vec<String>,
    /// Spend accrued by the chain's earlier runs; constant over this run.
    prior_model_spend_usd: f64,
    /// Spend accrued by this run's own stages.
    model_spend_usd: f64,
    outcome: Option<EvidenceOutcome>,
}
impl DecompositionMachine {
    pub fn new(
        request: DecompositionRequest,
        runtime: &TrustedRuntimeConfig,
    ) -> Result<Self, PlanningError> {
        let planning = PlanningRequest {
            request: request.request.derived_plan_envelope(),
            target_refs: request.target_refs,
            checkout_ref: request.checkout_ref,
            context_budget_bytes: request.context_budget_bytes,
        };
        Ok(Self {
            invocation: runtime.resolve(&planning)?,
            program: request.request,
            prd_ref: request.prd_ref,
            phase: Phase::Seed,
            sequence: 0,
            risk: None,
            artifacts: BTreeMap::new(),
            stages: Vec::new(),
            decisions: Vec::new(),
            critique_holds: 0,
            final_critique_defects: Vec::new(),
            prior_model_spend_usd: request.prior_model_spend_usd.max(0.0),
            model_spend_usd: 0.0,
            outcome: None,
        })
    }
    #[must_use]
    pub const fn next_stage(&self) -> Option<StageName> {
        match self.phase {
            Phase::Seed => Some(StageName::IntakeClassify),
            Phase::Snapshot => Some(StageName::ContextSnapshot),
            Phase::Architecture => Some(StageName::Architect),
            Phase::Critique => Some(StageName::Critique),
            Phase::Revise => Some(StageName::Revise),
            Phase::Decomposition => Some(StageName::Tickets),
            Phase::Terminal => None,
        }
    }
    pub fn stage_request(&mut self) -> Option<DecompositionStageExecutionRequest> {
        let name = self.next_stage()?;
        self.sequence += 1;
        Some(DecompositionStageExecutionRequest {
            invocation: self.invocation.clone(),
            program: self.program.clone(),
            prd_ref: self.prd_ref.clone(),
            name,
            sequence: self.sequence,
            artifacts: self.artifacts.clone(),
            risk_tier: self.risk,
            // Both stages respect the one epic envelope: admission sees the
            // chain's cumulative spend, prior runs included.
            prior_model_spend_usd: self.prior_model_spend_usd + self.model_spend_usd,
        })
    }
    pub fn apply_response(
        &mut self,
        response: DecompositionStageExecutionResponse,
    ) -> Result<(), PlanningError> {
        match response {
            DecompositionStageExecutionResponse::Completed(result) => self.apply(*result),
            DecompositionStageExecutionResponse::Failed(failure) => {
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
    fn apply(&mut self, result: DecompositionStageExecutionResult) -> Result<(), PlanningError> {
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
        if expected == StageName::IntakeClassify {
            self.risk = Some(result.classified_risk.ok_or_else(|| {
                PlanningError::Validation("seed stage omitted classification".to_owned())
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
            StageName::IntakeClassify => Phase::Snapshot,
            StageName::ContextSnapshot => Phase::Architecture,
            StageName::Architect => Phase::Critique,
            StageName::Revise => Phase::Critique,
            StageName::Critique => {
                self.final_critique_defects = defects;
                if verdict == StageVerdict::Go {
                    Phase::Decomposition
                } else {
                    if result.route_on_hold != Some(StageName::Revise) {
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
            StageName::Tickets => {
                match result.self_lint_exhaustion {
                    Some(exhaustion) => {
                        self.outcome = Some(escalated(
                            DECOMPOSITION_LINT_GATE,
                            exhaustion.iterations,
                            exhaustion.defects,
                        ));
                    }
                    None => self.outcome = Some(pending()),
                }
                Phase::Terminal
            }
            other => {
                return Err(PlanningError::Validation(format!(
                    "{} is not a decomposition-run stage",
                    other.as_str()
                )));
            }
        };
        Ok(())
    }
    fn add_record_spend(&mut self, record: &StageRecord) {
        self.model_spend_usd += record
            .model_invocations
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|item| item.cost_usd)
            .sum::<f64>();
    }
    pub fn finish(self) -> Result<EvidenceEnvelope, PlanningError> {
        if self.phase != Phase::Terminal {
            return Err(PlanningError::Validation(
                "workflow is not terminal".to_owned(),
            ));
        }
        let risk = self.risk.ok_or_else(|| {
            PlanningError::Validation("workflow has no classified risk".to_owned())
        })?;
        // Provenance pins the exact skills the run executed (their hashes
        // live in the versioned architect and tickets stage contracts).
        let skills = [StageName::Architect, StageName::Tickets]
            .into_iter()
            .map(|name| {
                load_contract(&self.invocation.contract_root, name)?
                    .skill_ref
                    .ok_or_else(|| {
                        PlanningError::Contract(format!(
                            "{} contract declares no skill_ref",
                            name.as_str()
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let budget = self.program.budgets.cost_usd;
        // Envelope accounting is chain-cumulative: the decomposition run
        // utilizes whatever the PRD runs left of the one epic envelope.
        let cumulative_spend = self.prior_model_spend_usd + self.model_spend_usd;
        let budget_utilization = if budget == 0.0 {
            0.0
        } else {
            cumulative_spend / budget
        };
        let assembled_at = Utc::now();
        let envelope = EvidenceEnvelope {
            schema_version: EVIDENCE_SCHEMA_VERSION.to_owned(),
            request_id: self.program.id,
            provenance: Provenance {
                workflow_version: DECOMPOSITION_WORKFLOW_VERSION.to_owned(),
                policy_version: POLICY_VERSION.to_owned(),
                skill_versions: Some(skills),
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
                    cumulative_spend,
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
            decisions: None,
            release: None,
            outcome: self.outcome.expect("terminal phase has outcome"),
        };
        let _ = validate_terminal_decomposition_envelope(&envelope)?;
        Ok(envelope)
    }
}

/// Validates the decomposition run's terminal envelope: pinned workflow
/// and policy versions, decomposition topology (ADR-0012: no standalone
/// human gate, so the tickets stage immediately follows critique GO and
/// every revise is followed by critique), then the declared-schema
/// validation every appended envelope passes.
pub fn validate_terminal_decomposition_envelope(
    envelope: &EvidenceEnvelope,
) -> Result<Vec<u8>, PlanningError> {
    if envelope.provenance.workflow_version != DECOMPOSITION_WORKFLOW_VERSION
        || envelope.provenance.policy_version != POLICY_VERSION
    {
        return Err(PlanningError::Validation(
            "incorrect workflow or policy version".to_owned(),
        ));
    }
    for (index, stage) in envelope.stages.iter().enumerate() {
        if stage.name == StageName::Tickets
            && !index
                .checked_sub(1)
                .and_then(|i| envelope.stages.get(i))
                .is_some_and(|p| p.name == StageName::Critique && p.verdict == StageVerdict::Go)
        {
            return Err(PlanningError::Validation(
                "tickets must immediately follow critique GO".to_owned(),
            ));
        }
        if stage.name == StageName::Revise
            && !envelope
                .stages
                .get(index + 1)
                .is_some_and(|s| s.name == StageName::Critique)
        {
            return Err(PlanningError::Validation(
                "revise must be followed by critique".to_owned(),
            ));
        }
    }
    let bytes =
        serde_json::to_vec(envelope).map_err(|e| PlanningError::Validation(e.to_string()))?;
    evidence::validate_declared(&bytes).map_err(|e| PlanningError::Validation(e.to_string()))?;
    Ok(bytes)
}

pub async fn run_decomposition_local<G: AccountedGatewayInvoker>(
    request: DecompositionRequest,
    runtime: &TrustedRuntimeConfig,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    store: &ArtifactStore,
) -> Result<EvidenceEnvelope, PlanningError> {
    let request_id = RequestId::from_bytes(*request.request.id.as_bytes())
        .ok_or_else(|| PlanningError::Validation("request id is not UUIDv7".to_owned()))?;
    let request_ref = RequestReference::new(request_id, None);
    let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
    let mut machine = DecompositionMachine::new(request, runtime)?;
    while let Some(stage_request) = machine.stage_request() {
        let response = match execute_decomposition_stage(
            stage_request.clone(),
            gateway,
            telemetry,
            workflow_span.as_ref(),
            &request_ref,
            store,
        )
        .await
        {
            Ok(result) => DecompositionStageExecutionResponse::Completed(Box::new(result)),
            Err(error) => DecompositionStageExecutionResponse::Failed(
                decomposition_failed_stage(
                    &stage_request,
                    error.to_string(),
                    gateway.take_accounting(),
                )
                .unwrap_or_else(|_| {
                    decomposition_fallback_failed_stage(&stage_request, error.to_string())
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
        ARCHITECTURE_SPEC_ARTIFACT, DAG_MANIFEST_PATH, DECOMPOSITION_LINT_GATE,
        DECOMPOSITION_TREE_ARTIFACT, DECOMPOSITION_WORKFLOW_VERSION, DecompositionFailedStage,
        DecompositionMachine, DecompositionRequest, DecompositionStageExecutionResponse,
        DecompositionStageExecutionResult, SelfLintExhaustion, decomposition_instruction,
        lint_decomposition_output, parse_tree, ticket_namespace,
        validate_terminal_decomposition_envelope,
    };
    use crate::workflow::TrustedRuntimeConfig;
    use chrono::Utc;
    use contracts::{
        OutcomeStatus, ProgramRequestEnvelope, RiskTier, StageKind, StageName, StageRecord,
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

    fn machine(prior_model_spend_usd: f64) -> DecompositionMachine {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let runtime = TrustedRuntimeConfig {
            checkout_root: root.clone(),
            repository_root: root.clone(),
            contract_root: root.join("contracts/stages"),
            artifact_database_url: String::new(),
        };
        DecompositionMachine::new(
            DecompositionRequest {
                request: program_envelope(),
                target_refs: vec![
                    "fixture/repo@0123456789abcdef0123456789abcdef01234567".to_owned(),
                ],
                checkout_ref: "fixture".to_owned(),
                context_budget_bytes: 1_000_000,
                prd_ref: digest(0x0d),
                prior_model_spend_usd,
            },
            &runtime,
        )
        .expect("decomposition machine")
    }

    fn digest(seed: u8) -> String {
        format!("sha256:{}", format!("{seed:02x}").repeat(32))
    }

    fn record(
        name: StageName,
        kind: StageKind,
        verdict_kind: VerdictKind,
        verdict: StageVerdict,
        defects: Option<Vec<String>>,
    ) -> StageRecord {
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
        StageRecord {
            stage_id: Uuid::parse_str("01900000-0000-7000-8000-000000000335").unwrap(),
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

    fn completed(result: DecompositionStageExecutionResult) -> DecompositionStageExecutionResponse {
        DecompositionStageExecutionResponse::Completed(Box::new(result))
    }

    fn result(record: StageRecord) -> DecompositionStageExecutionResult {
        DecompositionStageExecutionResult {
            record,
            artifacts: BTreeMap::new(),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: None,
            max_loops: None,
            self_lint_exhaustion: None,
        }
    }

    fn seed_result() -> DecompositionStageExecutionResult {
        let mut value = result(record(
            StageName::IntakeClassify,
            StageKind::Deterministic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            None,
        ));
        value.artifacts = BTreeMap::from([
            ("program-request.v0".to_owned(), digest(0x01)),
            ("prd.v1".to_owned(), digest(0x0d)),
            ("happy-gate.v1".to_owned(), digest(0x0e)),
        ]);
        value.classified_risk = Some(RiskTier::T1);
        value
    }

    fn snapshot_result() -> DecompositionStageExecutionResult {
        let mut value = result(record(
            StageName::ContextSnapshot,
            StageKind::Deterministic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            None,
        ));
        value.artifacts = BTreeMap::from([
            ("repomap.v2".to_owned(), digest(0x02)),
            ("source-context.v1".to_owned(), digest(0x03)),
        ]);
        value
    }

    fn architect_result() -> DecompositionStageExecutionResult {
        let mut value = result(record(
            StageName::Architect,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            None,
        ));
        value.artifacts = BTreeMap::from([
            ("plan.v1".to_owned(), digest(0x04)),
            (ARCHITECTURE_SPEC_ARTIFACT.to_owned(), digest(0x04)),
        ]);
        value
    }

    fn critique_result(verdict: StageVerdict) -> DecompositionStageExecutionResult {
        let defects = (verdict == StageVerdict::Hold)
            .then(|| vec!["DEFECT: the spec lacks a data-flow story".to_owned()]);
        let mut value = result(record(
            StageName::Critique,
            StageKind::Probabilistic,
            VerdictKind::GoHold,
            verdict,
            defects,
        ));
        value.route_on_hold = (verdict == StageVerdict::Hold).then_some(StageName::Revise);
        value.max_loops = Some(3);
        value
    }

    fn revise_result() -> DecompositionStageExecutionResult {
        let mut value = result(record(
            StageName::Revise,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            None,
        ));
        value.artifacts = BTreeMap::from([
            ("plan.v1".to_owned(), digest(0x05)),
            (ARCHITECTURE_SPEC_ARTIFACT.to_owned(), digest(0x05)),
        ]);
        value
    }

    fn tickets_result(exhaustion: Option<SelfLintExhaustion>) -> DecompositionStageExecutionResult {
        let defects = exhaustion.as_ref().map(|value| value.defects.clone());
        let mut value = result(record(
            StageName::Tickets,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            defects,
        ));
        if exhaustion.is_none() {
            value.artifacts = BTreeMap::from([
                ("tickets.v1".to_owned(), digest(0x06)),
                (DECOMPOSITION_TREE_ARTIFACT.to_owned(), digest(0x06)),
            ]);
        }
        value.self_lint_exhaustion = exhaustion;
        value
    }

    /// The machine walk: seed, snapshot, architecture, critique GO,
    /// decomposition terminates Pending; the terminal envelope pins the
    /// decomposition workflow version and both hash-pinned skills.
    #[test]
    fn happy_path_terminates_pending_and_validates() {
        let mut machine = machine(0.0);
        for result in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
            tickets_result(None),
        ] {
            assert!(machine.stage_request().is_some());
            machine.apply_response(completed(result)).expect("applies");
        }
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
        assert_eq!(
            envelope.provenance.workflow_version,
            DECOMPOSITION_WORKFLOW_VERSION
        );
        let skills = envelope.provenance.skill_versions.as_deref().unwrap();
        let paths: Vec<&str> = skills.iter().map(|skill| skill.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                ".agent/workflows/architect.md",
                ".agent/workflows/tickets.md"
            ]
        );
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
                "architect",
                "critique",
                "tickets"
            ]
        );
        assert_eq!(envelope.policy.risk_tier, RiskTier::T1);
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    /// The critique loop: a HOLD routes to revise, revise re-enters
    /// critique, and a GO proceeds to the decomposition stage.
    #[test]
    fn critique_hold_routes_through_revise_then_proceeds() {
        let mut machine = machine(0.0);
        for result in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Hold),
        ] {
            machine.stage_request();
            machine.apply_response(completed(result)).expect("applies");
        }
        assert_eq!(machine.next_stage(), Some(StageName::Revise));
        machine.stage_request();
        machine
            .apply_response(completed(revise_result()))
            .expect("applies");
        assert_eq!(machine.next_stage(), Some(StageName::Critique));
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Go)))
            .expect("applies");
        assert_eq!(machine.next_stage(), Some(StageName::Tickets));
        machine.stage_request();
        machine
            .apply_response(completed(tickets_result(None)))
            .expect("applies");
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    /// Critique exhaustion at the contract's max_loops escalates with the
    /// final critique's named defects; no decomposition stage runs.
    #[test]
    fn critique_exhaustion_escalates() {
        let mut machine = machine(0.0);
        for result in [seed_result(), snapshot_result(), architect_result()] {
            machine.stage_request();
            machine.apply_response(completed(result)).expect("applies");
        }
        for _ in 0..2 {
            machine.stage_request();
            machine
                .apply_response(completed(critique_result(StageVerdict::Hold)))
                .expect("applies");
            machine.stage_request();
            machine
                .apply_response(completed(revise_result()))
                .expect("applies");
        }
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Hold)))
            .expect("applies");
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().unwrap();
        assert_eq!(escalation.gate, "critique");
        assert_eq!(escalation.iterations, 3);
        assert_eq!(
            escalation.defects,
            ["DEFECT: the spec lacks a data-flow story"]
        );
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    /// AC4 (exhaustion path, machine half): self-lint exhaustion escalates
    /// under the decomposition-lint gate with the surviving violations;
    /// nothing refusable reaches the terminal outcome.
    #[test]
    fn self_lint_exhaustion_escalates() {
        let mut machine = machine(0.0);
        for result in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
        ] {
            machine.stage_request();
            machine.apply_response(completed(result)).expect("applies");
        }
        machine.stage_request();
        machine
            .apply_response(completed(tickets_result(Some(SelfLintExhaustion {
                iterations: 3,
                defects: vec![
                    "tickets/MAMBO-785-01.md:1:1 TKT001 bad title. Remedy: fix".to_owned(),
                ],
            }))))
            .expect("applies");
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().unwrap();
        assert_eq!(escalation.gate, DECOMPOSITION_LINT_GATE);
        assert_eq!(escalation.iterations, 3);
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    /// A failed stage abandons the run with the failure detail as the
    /// outcome measure.
    #[test]
    fn failed_stage_abandons_run() {
        let mut machine = machine(0.0);
        machine.stage_request();
        machine
            .apply_response(completed(seed_result()))
            .expect("applies");
        machine.stage_request();
        machine
            .apply_response(DecompositionStageExecutionResponse::Failed(
                DecompositionFailedStage {
                    record: record(
                        StageName::ContextSnapshot,
                        StageKind::Deterministic,
                        VerdictKind::PassFail,
                        StageVerdict::Fail,
                        Some(vec!["checkout unavailable".to_owned()]),
                    ),
                    detail: "checkout unavailable".to_owned(),
                },
            ))
            .expect("applies");
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Abandoned);
        assert_eq!(
            envelope.outcome.measures.as_deref().unwrap(),
            ["checkout unavailable"]
        );
    }

    /// AC5: every stage request carries the chain-cumulative spend (prior
    /// runs plus this run's accrual) and the terminal envelope attributes
    /// this run's own cost while utilizing the one epic envelope.
    #[test]
    fn spend_is_chain_cumulative_and_attributed() {
        let mut machine = machine(1.0);
        let first = machine.stage_request().expect("seed request");
        assert!((first.prior_model_spend_usd - 1.0).abs() < 1e-9);
        machine
            .apply_response(completed(seed_result()))
            .expect("applies");
        machine.stage_request();
        machine
            .apply_response(completed(snapshot_result()))
            .expect("applies");
        let architect_request = machine.stage_request().expect("architect request");
        assert!((architect_request.prior_model_spend_usd - 1.0).abs() < 1e-9);
        machine
            .apply_response(completed(architect_result()))
            .expect("applies");
        // The architecture stage recorded one $0.25 invocation.
        let critique_request = machine.stage_request().expect("critique request");
        assert!((critique_request.prior_model_spend_usd - 1.25).abs() < 1e-9);
        machine
            .apply_response(completed(critique_result(StageVerdict::Go)))
            .expect("applies");
        machine.stage_request();
        machine
            .apply_response(completed(tickets_result(None)))
            .expect("applies");
        let envelope = machine.finish().expect("terminal envelope");
        // Own spend: architect + critique + tickets at $0.25 each.
        assert!((envelope.economics.model_cost_usd - 0.75).abs() < 1e-9);
        // Utilization is chain-cumulative over the $40 epic envelope.
        assert!((envelope.economics.budget_utilization - (1.75 / 40.0)).abs() < 1e-9);
        assert!(envelope.policy.exceptions.is_none());
    }

    /// AC5: cumulative overshoot of the epic envelope records the frozen
    /// budget-overshoot exception even when this run's own spend is small.
    #[test]
    fn cumulative_overshoot_records_exception() {
        let mut machine = machine(39.9);
        for result in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
            tickets_result(None),
        ] {
            machine.stage_request();
            machine.apply_response(completed(result)).expect("applies");
        }
        let envelope = machine.finish().expect("terminal envelope");
        assert!((envelope.economics.model_cost_usd - 0.75).abs() < 1e-9);
        assert!(envelope.economics.budget_utilization > 1.0);
        assert!(envelope.policy.exceptions.is_some());
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    /// The terminal validator refuses decomposition-run topology breaks:
    /// tickets not immediately after critique GO, revise without critique.
    #[test]
    fn terminal_validator_refuses_broken_topology() {
        let mut machine = machine(0.0);
        for result in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
            tickets_result(None),
        ] {
            machine.stage_request();
            machine.apply_response(completed(result)).expect("applies");
        }
        let envelope = machine.finish().expect("terminal envelope");

        let mut no_go = envelope.clone();
        no_go.stages[3].verdict = StageVerdict::Hold;
        assert!(validate_terminal_decomposition_envelope(&no_go).is_err());

        let mut dangling_revise = envelope.clone();
        let mut revise = envelope.stages[2].clone();
        revise.name = StageName::Revise;
        dangling_revise.stages.push(revise);
        assert!(validate_terminal_decomposition_envelope(&dangling_revise).is_err());

        let mut wrong_version = envelope;
        wrong_version.provenance.workflow_version = "planning-loop.v1".to_owned();
        assert!(validate_terminal_decomposition_envelope(&wrong_version).is_err());
    }

    #[test]
    fn ticket_namespace_is_deterministic() {
        let id = Uuid::parse_str("01900000-0000-7000-8000-000000000311").unwrap();
        assert_eq!(ticket_namespace(id), "MAMBO-785");
        assert_eq!(ticket_namespace(id), ticket_namespace(id));
    }

    // ---- file-block grammar ----

    const CONFORMING_TICKET: &str = "\
# MAMBO-785-01 — Build the widget

**Sprint:** 9 / W9 · **Priority:** P0 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** none.

**Spec basis:** architecture spec, Component Boundaries.

## 1. Why

Because the epic requires it.

## 2. Required change

Change `crates/widget/src/lib.rs:1`.

## 3. Acceptance criteria

- [ ] One criterion.

## 4. Out of scope

Everything else.

## 5. Permitted new dependencies

None.

## 6. Live seams

None. The widget fixture stubs no external boundary.
";

    fn conforming_manifest() -> String {
        serde_json::json!({
            "schema_version": "program-dag.v0",
            "ticket_namespace": "MAMBO-785",
            "tickets": [{
                "id": "MAMBO-785-01",
                "path": "tickets/MAMBO-785-01.md",
                "title": "Build the widget",
                "risk_tier": "T1",
                "budget_usd": 2.0
            }],
            "edges": [],
            "p0_coverage": {}
        })
        .to_string()
    }

    fn conforming_tree() -> String {
        format!(
            "===FILE: tickets/MAMBO-785-01.md===\n{CONFORMING_TICKET}===END FILE===\n\
             ===FILE: {DAG_MANIFEST_PATH}===\n{}\n===END FILE===\n",
            conforming_manifest()
        )
    }

    #[test]
    fn parse_tree_round_trips_file_blocks() {
        let tree = parse_tree(&conforming_tree()).expect("parses");
        assert_eq!(tree.files.len(), 2);
        assert_eq!(
            tree.files.get("tickets/MAMBO-785-01.md").unwrap(),
            CONFORMING_TICKET
        );
    }

    #[test]
    fn parse_tree_refuses_grammar_breaks() {
        let unclosed = "===FILE: a.md===\ncontent\n";
        assert!(parse_tree(unclosed).unwrap_err()[0].contains("never closed"));
        let stray_end = "===END FILE===\n";
        let violations = parse_tree(stray_end).unwrap_err();
        assert!(
            violations
                .iter()
                .any(|v| v.contains("without an open block"))
        );
        assert!(parse_tree("prose only").unwrap_err()[0].contains("no file blocks"));
        let duplicate =
            "===FILE: a.md===\nx\n===END FILE===\n===FILE: a.md===\ny\n===END FILE===\n";
        assert!(parse_tree(duplicate).unwrap_err()[0].contains("duplicate file path"));
    }

    // ---- in-stage self-lint ----

    #[test]
    fn lint_accepts_conforming_tree() {
        let (tree, manifest) =
            lint_decomposition_output(&conforming_tree(), "MAMBO-785", 40.0, &[])
                .expect("conforming tree lints clean");
        assert_eq!(tree.files.len(), 2);
        assert_eq!(manifest.tickets.len(), 1);
    }

    #[test]
    fn lint_refuses_missing_manifest() {
        let output =
            format!("===FILE: tickets/MAMBO-785-01.md===\n{CONFORMING_TICKET}===END FILE===\n");
        let violations = lint_decomposition_output(&output, "MAMBO-785", 40.0, &[]).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("is missing")));
    }

    #[test]
    fn lint_refuses_namespace_mismatch() {
        let violations =
            lint_decomposition_output(&conforming_tree(), "MAMBO-999", 40.0, &[]).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("ticket_namespace")));
    }

    #[test]
    fn lint_refuses_title_id_mismatch() {
        let output = conforming_tree().replace(
            "# MAMBO-785-01 — Build the widget",
            "# MAMBO-785-02 — Build the widget",
        );
        let violations = lint_decomposition_output(&output, "MAMBO-785", 40.0, &[]).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("H1 line")));
    }

    #[test]
    fn lint_refuses_undeclared_tree_file() {
        let output = format!(
            "{}===FILE: notes.md===\nstray\n===END FILE===\n",
            conforming_tree()
        );
        let violations = lint_decomposition_output(&output, "MAMBO-785", 40.0, &[]).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("not declared")));
    }

    #[test]
    fn lint_surfaces_ticket_rule_violations_with_location() {
        let output = conforming_tree().replace("- [ ] One criterion.", "No checkbox here.");
        let violations = lint_decomposition_output(&output, "MAMBO-785", 40.0, &[]).unwrap_err();
        assert!(
            violations
                .iter()
                .any(|v| v.starts_with("tickets/MAMBO-785-01.md:") && v.contains("TKT"))
        );
    }

    #[test]
    fn lint_refuses_uncovered_p0_requirement() {
        let p0 = ["- P0: the widget must exist.".to_owned()];
        let violations =
            lint_decomposition_output(&conforming_tree(), "MAMBO-785", 40.0, &p0).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("DAG006")));
    }

    #[test]
    fn instruction_carries_rework_violations() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            Some("tickets/MAMBO-785-01.md:1:1 TKT001 bad title"),
        );
        assert!(instruction.contains("SELF-LINT REWORK"));
        assert!(instruction.contains("TKT001 bad title"));
        assert!(instruction.contains("- P0: must exist."));
        assert!(instruction.contains("MAMBO-785-01"));
    }
}
