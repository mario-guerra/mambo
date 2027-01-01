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
    PlanningRequest, ResolvedPlanningInvocation, StageExecutionRequest, StageRecordContent,
    TrustedRuntimeConfig, compute_probabilistic_stage, deterministic_report, escalated,
    execution_stage_id, failing_verdict, load_contract, pending, put_bytes, put_json, record,
    substitute_inputs,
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
const DESIGN_VERIFY_GATE: &str = "design-verify";
/// Logical artifact carrying the architecture spec; the frozen critique
/// and revise contracts review it under their `plan.v1` input handle.
pub const ARCHITECTURE_SPEC_ARTIFACT: &str = "architecture-spec.v1";
/// Logical artifact carrying the decomposition tree index: a JSON map
/// from tree path to the CAS reference of that file's bytes.
pub const DECOMPOSITION_TREE_ARTIFACT: &str = "decomposition-tree.v1";

/// The ratified architecture spec digest of a decomposition terminal: the
/// LAST architect-or-revise stage's sole artifact. The architect stage
/// records exactly the spec document ([`execute_architecture_stage`]
/// records `vec![output_ref]`), and every revise iteration re-emits the
/// spec as its one `plan.v1` artifact — the identical convention the
/// planning-loop resume extractor reads, which this delegates to. Gate D
/// publication co-publishes these exact bytes next to the member tickets.
pub fn architecture_spec_digest(terminal: &EvidenceEnvelope) -> Result<String, String> {
    crate::plan_resume::prior_plan_digest(terminal)
}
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

/// Selects historical completion replay or the current decomposition path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecompositionMode {
    #[default]
    Legacy,
    Standard,
}

/// Durable, caller-supplied decomposition-run data (stable references
/// only), dispatched after the ratified PRD's approval is consumed.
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
    /// Operator rejection note from a Gate D human rejection (MAMBO-3-47):
    /// present only on the single rejection-triggered rework run, where the
    /// tickets stage must see it verbatim in its stage input. Serde-default
    /// so journaled pre-3-47 requests replay unchanged.
    #[serde(default)]
    pub rejection_note: Option<String>,
    /// Old durable requests lack this field and must only replay recorded stages.
    #[serde(default)]
    pub mode: DecompositionMode,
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
    /// Gate D human-rejection note (MAMBO-3-47), threaded verbatim from
    /// [`DecompositionRequest::rejection_note`]; only the tickets stage
    /// consumes it. Serde-default so journaled requests replay unchanged.
    #[serde(default)]
    pub rejection_note: Option<String>,
    #[serde(default)]
    pub mode: DecompositionMode,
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
    "\n\nARCHITECTURE SPEC CONTRACT (decomposition run): the pinned epic-brief input \
     is the binding product authority. The ratified-prd narrative explains intent, \
     while its machine-generated authority sections mirror the epic and cannot \
     override it. \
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
    named_invariants: &[prd_lint::NamedInvariant],
    violations: Option<&str>,
    rejection_note: Option<&str>,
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
         `none`; exactly one **Spec basis:** line, immediately followed by a \
         `**Summary:** <one concise plain-English sentence, at most 120 \
         characters>` line; the numbered sections \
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
         p0_coverage, keyed byte-exactly:\n{p0_block}\n\
         - QUANTITATIVE LIMIT PROVENANCE (TKT013): program tickets carry a \
         numeric phase >= 7, so every enforced quantitative limit — any currency \
         amount (`$` plus a digit, or `<number> USD`) or any standalone number \
         in the same sentence as `cap`, `ceiling`, `cutoff`, `limit`, `budget`, \
         `timeout`, or `max` — MUST carry an inline provenance tag \
         `(operator-stated: <source>)` or `(derived: <one-line derivation>)` in \
         that same sentence.\n\
         - VERIFICATION-SURFACE AUTHORIZATION: the execution verify stage \
         fail-closes any patch touching the verification surface — \
         `config/test-commands.v2.toml`, `config/verification-profiles.v1.toml`, \
         anything under `.cargo/`, any `rust-toolchain*` file, or `deny.toml` — \
         unless the ticket declares that exact file in a `Deliverable paths:` \
         block (a line whose text is exactly `Deliverable paths:` followed by \
         `- <repo-relative path>` list items, placed in the ticket body after \
         the `## 2. Required change` heading). Whenever a ticket's required \
         change or acceptance criteria direct the implementer to register, \
         edit, or remove entries in one of these files (for example wiring new \
         deterministic test commands), the ticket MUST carry that block naming \
         each such file; a ticket that demands a surface edit without declaring \
         it is undeliverable as written.\n\
         - VERTICAL ENTRY-POINT WIRING: whenever a scaffold ticket creates a \
         placeholder product entry point (such as `app/page.tsx` or `src/main.rs`), \
         a subsequent ticket (the UI ticket or a dedicated final vertical-integration \
         ticket) MUST list that entry point in `Deliverable paths:` and replace the \
         placeholder with the real wired application connecting all UI components \
         and backend routes, including the real server bootstrap (such as \
         `instrumentation.ts`) that binds runtime dependencies from environment \
         variables without test-harness injection. Cross-cutting backend seams \
         deferred as out of scope in an earlier route ticket MUST be wired by the \
         ticket that introduces them or by the final integration ticket. When an \
         epic forbids live external credentials at merge, the product MUST still \
         ship the real wire-protocol adapter (e.g., real WebSocket/HTTP client) \
         exercised against a local loopback fake server rather than a stub or \
         in-process harness. Browser E2E tests (`tests/e2e/**`) MUST be black-box \
         browser-only against the running server at `/`: they MUST NOT import \
         server route handlers, `app/**`/`lib/**` server code, or runtime test \
         harnesses in-process, MUST NOT mock internal app routes on the happy path, \
         and MUST click real UI controls and assert observable state transitions \
         (not merely element presence or enabled state). For UI products, the \
         final integration ticket MUST register `test:e2e` in \
         `config/test-commands.v2.toml` (and declare `config/test-commands.v2.toml` \
         in `Deliverable paths:`).\n\
         - TICKET BLAST-RADIUS CEILING: keep every emitted member ticket focused \
         so a single execution container can implement and verify it in one pass: \
         NEVER bundle more than 1 workspace crate (`crates/<name>/`) or more than \
         5 substantial existing source files into one ticket when they represent \
         distinct layers (e.g., orchestration producer changes, dashboard backend \
         API, and dashboard frontend assets MUST be separate DAG tickets with \
         explicit dependency edges rather than one oversized ticket).\n\
         - UI VERTICAL SLICING & PROTOTYPE FIDELITY: for frontend/UI tickets, \
         NEVER isolate stylesheets (`*.css`) into a separate ticket or slice from \
         the HTML/JS/TS modules that emit their CSS classes; slice vertically by \
         surface so every ticket that creates or updates DOM markup also owns its \
         corresponding stylesheet rules and CSS-to-DOM coverage tests. Whenever an \
         epic names a committed reference prototype (e.g., `docs/design/*.html`), \
         every UI ticket MUST cite that exact repo path as the authoritative visual \
         and structural spec so builders port its design tokens, class structure, \
         and layout geometry verbatim instead of reconstructing from prose.\n\
         - CONTRACT-FIRST FAN-OUT: whenever the program DAG fans out into two or \
         more parallel lanes, their common upstream foundation ticket MUST commit \
         every cross-lane type, closed enum, API request/response envelope, error \
         code, exported seam signature, and canonical golden fixture into a \
         dedicated shared contracts module (such as `lib/contracts/` or \
         `crates/contracts/`) BEFORE any parallel lane starts. Downstream parallel \
         tickets MUST import those contract types and golden fixtures verbatim, \
         MUST NOT redeclare shared seam types locally, and MUST NOT modify the \
         shared contracts module during parallel fan-out.{}",
        sandbox::committed_toolchain().planning_prompt_block()
    );
    if !named_invariants.is_empty() {
        let invariant_block = named_invariants
            .iter()
            .map(|invariant| format!("{}: {}", invariant.id, invariant.claim))
            .collect::<Vec<_>>()
            .join("\n");
        instruction.push_str(&format!(
            "\n- INVARIANT STAMPING (MAMBO-3-66): the ratified PRD names the \
             behavioral invariants listed below. Stamp every ticket with the ids \
             its scope is responsible for upholding, in a block opened by a line \
             whose text is exactly `{marker}` followed by `- INV-<N>` list items \
             (one id per line, copied verbatim from the list below including any \
             leading zero such as `INV-01`, the id and nothing else, no claim text). \
             Place the block in the ticket body, after the `## 2. Required change` \
             heading. Every id listed below MUST be stamped on at least one ticket, \
             and a ticket MUST NOT stamp an id that is not listed — both are \
             fail-closed defects at plan review (Gate D):\n{invariant_block}",
            marker = ticket_lint::INVARIANT_STAMP_MARKER,
        ));
    }
    if let Some(note) = rejection_note {
        instruction.push_str(
            "\n\nOPERATOR REJECTION NOTE (Gate D ratification, MAMBO-3-47): a human \
             operator rejected the previously emitted ticket DAG at ratification. \
             This run is the single authorized rework. Address every point of the \
             note below in the re-emitted tree:\n",
        );
        instruction.push_str(note);
    }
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

/// Internal artifact-map key the Gate-D transformer uses to persist a
/// failing independent validation's canonical findings (JSON array of
/// strings) and the key the retried `tickets` stage consumes through the
/// existing `violations_context` path.
pub const GATE_D_VIOLATIONS_ARTIFACT: &str = "gate-d-violations.v1";
/// Escalation gate name recorded when a second, post-retry Gate-D
/// validation fails: distinct from [`DECOMPOSITION_LINT_GATE`], which
/// covers the pre-emission self-lint exhaustion.
pub const GATE_D_MACHINE_GATE: &str = "gate-d-machine";

/// The outcome of reading one CAS-addressed byte string on the Gate-D
/// boundary: found content, an absent row, a digest-verification failure
/// (corruption), or a store-native read failure with its reason. Offline
/// tests construct these directly to drive [`validate_gate_d`]; the
/// production loader ([`load_gate_d_members`]) derives them from the real
/// `ArtifactStore`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDReadOutcome {
    Found(Vec<u8>),
    Missing,
    Corrupt,
    Unreadable(String),
}

/// Independent, pure Gate-D validator (ADR-0012 §Gate D): given the raw
/// bytes behind the `decomposition-tree.v1` CAS reference (as a
/// [`GateDReadOutcome`]) and the read outcome of every member the decoded
/// index names, re-derives the tree/manifest/ticket correspondence from
/// scratch and re-runs the frozen contract primitives
/// (`ticket_lint::lint_ticket`, `program_dag::validate_dag`) independently
/// of the decomposition stage's own in-stage self-lint
/// ([`lint_decomposition_output`]), which this function never calls.
///
/// For every member supplied as `Found`, this function independently
/// recomputes the content digest with the repository's own CAS digest
/// primitive ([`artifact_store::digest`]) and compares it against the
/// digest the tree index declares for that path; a mismatch is reported
/// as corruption even though the caller tagged the read `Found`. This is
/// what makes the validator's tamper evidence independent of whatever
/// classification a loader attaches to a read outcome.
///
/// Returns a canonical (sorted, deduplicated) list of findings; an empty
/// list is a Gate-D pass.
#[must_use]
pub fn validate_gate_d(
    tree_index: &GateDReadOutcome,
    members: &BTreeMap<String, GateDReadOutcome>,
    namespace: &str,
    envelope_budget_usd: f64,
    p0_requirements: &[String],
    named_invariants: Option<&[String]>,
) -> Vec<String> {
    let mut findings = Vec::new();
    let index_bytes = match tree_index {
        GateDReadOutcome::Found(bytes) => bytes,
        GateDReadOutcome::Missing => {
            findings.push(format!(
                "GATE-D: {DECOMPOSITION_TREE_ARTIFACT} is missing from the artifact store"
            ));
            return canonicalize(findings);
        }
        GateDReadOutcome::Corrupt => {
            findings.push(format!(
                "GATE-D: {DECOMPOSITION_TREE_ARTIFACT} failed digest verification (corruption)"
            ));
            return canonicalize(findings);
        }
        GateDReadOutcome::Unreadable(reason) => {
            findings.push(format!(
                "GATE-D: {DECOMPOSITION_TREE_ARTIFACT} is unreadable: {reason}"
            ));
            return canonicalize(findings);
        }
    };
    let index: DecompositionTreeIndex = match serde_json::from_slice(index_bytes) {
        Ok(index) => index,
        Err(error) => {
            findings.push(format!(
                "GATE-D: {DECOMPOSITION_TREE_ARTIFACT} is not a valid tree index: {error}"
            ));
            return canonicalize(findings);
        }
    };
    if index.schema_version != DECOMPOSITION_TREE_SCHEMA_VERSION {
        findings.push(format!(
            "GATE-D: tree index schema_version is {:?}, expected {:?}",
            index.schema_version, DECOMPOSITION_TREE_SCHEMA_VERSION
        ));
    }
    if !index.files.contains_key(DAG_MANIFEST_PATH) {
        findings.push(format!(
            "GATE-D: {DAG_MANIFEST_PATH} is not named by the tree index"
        ));
    }
    // Member/index correspondence: every read outcome supplied must be
    // named by the index (extraneous members), and every indexed path
    // must have a supplied read outcome (unaccounted members).
    for path in members.keys() {
        if !index.files.contains_key(path) {
            findings.push(format!(
                "GATE-D: {path} was read but is not named by the tree index"
            ));
        }
    }
    let mut manifest: Option<ProgramDagManifest> = None;
    let mut ticket_contents: BTreeMap<String, String> = BTreeMap::new();
    for path in index.files.keys() {
        match members.get(path) {
            None => findings.push(format!(
                "GATE-D: {path} is named by the tree index but was never read"
            )),
            Some(GateDReadOutcome::Missing) => {
                findings.push(format!("GATE-D: {path} is missing from the artifact store"));
            }
            Some(GateDReadOutcome::Corrupt) => {
                findings.push(format!(
                    "GATE-D: {path} failed digest verification (corruption)"
                ));
            }
            Some(GateDReadOutcome::Unreadable(reason)) => {
                findings.push(format!("GATE-D: {path} is unreadable: {reason}"));
            }
            Some(GateDReadOutcome::Found(bytes)) => {
                // Independent tamper evidence: re-derive the digest from
                // the actual bytes with the repository's own CAS digest
                // primitive and compare it against the digest the tree
                // index declared for this path, rather than trusting
                // whatever classification the caller supplied. This is
                // what lets `validate_gate_d` catch a post-index mutation
                // on its own, even when fed a `Found` outcome.
                let declared_digest = &index.files[path];
                let actual_digest = artifact_store::digest(bytes);
                if &actual_digest != declared_digest {
                    findings.push(format!(
                        "GATE-D: {path} failed digest verification (corruption): index declares {declared_digest}, content hashes to {actual_digest}"
                    ));
                    continue;
                }
                match String::from_utf8(bytes.clone()) {
                    Err(_) => findings.push(format!("GATE-D: {path} is not UTF-8")),
                    Ok(content) if path == DAG_MANIFEST_PATH => {
                        match serde_json::from_str::<ProgramDagManifest>(&content) {
                            Ok(parsed) => manifest = Some(parsed),
                            Err(error) => findings.push(format!(
                                "{DAG_MANIFEST_PATH}: invalid program-dag manifest: {error}"
                            )),
                        }
                    }
                    Ok(content) => {
                        ticket_contents.insert(path.clone(), content);
                    }
                }
            }
        }
    }
    if let Some(manifest) = &manifest {
        for violation in program_dag::validate_dag(manifest, envelope_budget_usd, p0_requirements) {
            findings.push(format!(
                "{DAG_MANIFEST_PATH}: {} {}",
                violation.rule, violation.message
            ));
        }
        if manifest.ticket_namespace != namespace {
            findings.push(format!(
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
            if !index.files.contains_key(&ticket.path) {
                findings.push(format!(
                    "{DAG_MANIFEST_PATH}: ticket {} declares unindexed file {}",
                    ticket.id, ticket.path
                ));
            }
        }
        for path in ticket_contents.keys() {
            if !declared.contains(path.as_str()) {
                findings.push(format!(
                    "{DAG_MANIFEST_PATH}: tree file {path} is not declared by any ticket"
                ));
            }
        }
    }
    for (path, content) in &ticket_contents {
        for violation in ticket_lint::lint_ticket(content) {
            findings.push(format!(
                "{path}:{}:{} {} {} Remedy: {}",
                violation.line,
                violation.column,
                violation.rule,
                violation.message,
                violation.remedy
            ));
        }
    }
    findings.extend(invariant_stamp_findings(named_invariants, &ticket_contents));
    canonicalize(findings)
}

/// Finding id for a ticket stamp that names no invariant the ratified PRD
/// declares (MAMBO-3-66): resolution is exact, so an unknown id is a
/// fail-closed defect rather than a near-miss the machine repairs.
pub const INVARIANT_STAMP_UNKNOWN_RULE: &str = "INV001";
/// Finding id for a declared PRD invariant no ticket stamps (MAMBO-3-66):
/// the invariant-level deepening of the P0-coverage rule.
pub const INVARIANT_STAMP_UNCOVERED_RULE: &str = "INV002";

/// The invariant-stamping half of the decomposition validation
/// (MAMBO-3-66), shared byte-for-byte by the in-stage self-lint and the
/// independent Gate D validator so the two halves never disagree.
///
/// `declared` is the ratified PRD's named-invariant ids, or `None` when
/// the PRD declares no `Named invariants:` section at all — the recorded
/// skip, under which this function is a no-op and a program validates
/// exactly as it did before invariant stamping existed (opt-in rollout).
///
/// With a declaration present, two rules apply over the tree's ticket
/// files: every stamped id must resolve to a declared invariant
/// ([`INVARIANT_STAMP_UNKNOWN_RULE`]), and every declared invariant must
/// be stamped on at least one ticket
/// ([`INVARIANT_STAMP_UNCOVERED_RULE`]). Only stamps the frozen ticket
/// lint accepts ([`ticket_lint::stamped_invariants`]) count, so a
/// malformed stamp never passes as coverage.
fn invariant_stamp_findings(
    declared: Option<&[String]>,
    tickets: &BTreeMap<String, String>,
) -> Vec<String> {
    let Some(declared) = declared else {
        return Vec::new();
    };
    let mut findings = Vec::new();
    let mut covered: BTreeSet<String> = BTreeSet::new();
    for (path, content) in tickets {
        if path == DAG_MANIFEST_PATH {
            continue;
        }
        for stamp in ticket_lint::stamped_invariants(content) {
            if declared.contains(&stamp) {
                covered.insert(stamp);
            } else {
                findings.push(format!(
                    "{path}: {INVARIANT_STAMP_UNKNOWN_RULE} stamped invariant {stamp} is \
                     not declared by the ratified PRD's `{}` section",
                    prd_lint::NAMED_INVARIANTS_MARKER
                ));
            }
        }
    }
    for id in declared {
        if !covered.contains(id) {
            findings.push(format!(
                "TREE: {INVARIANT_STAMP_UNCOVERED_RULE} PRD invariant {id} is stamped on \
                 no ticket; stamp it on every ticket whose scope upholds it"
            ));
        }
    }
    findings
}

/// Sorts and deduplicates a Gate-D finding list (canonical form).
fn canonicalize(mut findings: Vec<String>) -> Vec<String> {
    findings.sort();
    findings.dedup();
    findings
}

/// Store-backed Gate-D loader: resolves the `decomposition-tree.v1` CAS
/// reference and every member it names into [`GateDReadOutcome`] values,
/// recomputing digests through the live `ArtifactStore`'s own CAS
/// primitives (`ArtifactStore::get` re-verifies the stored digest against
/// the stored bytes on every read). An absent row is distinguished from a
/// digest mismatch (corruption) and from any other store-native read
/// failure, whose classification and reason are retained verbatim.
pub async fn load_gate_d_members(
    store: &ArtifactStore,
    tree_ref: &str,
) -> (GateDReadOutcome, BTreeMap<String, GateDReadOutcome>) {
    let tree_index = fetch_gate_d_outcome(store, tree_ref).await;
    let mut members = BTreeMap::new();
    if let GateDReadOutcome::Found(bytes) = &tree_index
        && let Ok(index) = serde_json::from_slice::<DecompositionTreeIndex>(bytes)
    {
        for (path, digest) in index.files {
            let outcome = fetch_gate_d_outcome(store, &digest).await;
            members.insert(path, outcome);
        }
    }
    (tree_index, members)
}

async fn fetch_gate_d_outcome(store: &ArtifactStore, reference: &str) -> GateDReadOutcome {
    match store.get(reference).await {
        Ok(Some(artifact)) => GateDReadOutcome::Found(artifact.content),
        Ok(None) => GateDReadOutcome::Missing,
        Err(artifact_store::ArtifactStoreError::DigestMismatch) => GateDReadOutcome::Corrupt,
        Err(error) => GateDReadOutcome::Unreadable(error.to_string()),
    }
}

/// The shared production Gate-D post-stage transformer (the sole location
/// that encodes Gate-D success/failure through the existing
/// `DecompositionStageExecutionResult` fields): applied to every completed
/// stage result, it is a no-op for every stage but a successfully emitted
/// `tickets` stage (a self-lint exhaustion is left untouched — it is a
/// distinct, pre-emission escalation).
///
/// On an independent pass: preserves `decomposition-tree.v1` in the
/// internal artifact map, keeps the validated tree-index digest first in
/// `StageRecord.artifacts`, removes any stale `gate-d-violations.v1` key,
/// and leaves `StageRecord.defects` empty.
///
/// On an independent failure: persists the canonical violation array as
/// JSON to CAS, maps `gate-d-violations.v1` to that reference in the
/// internal artifact map, sets `StageRecord.defects` to the same array,
/// and sets `StageRecord.artifacts` to exactly `[tree_ref, violations_ref]`
/// (in that order). `self_lint_exhaustion` is always preserved as `None`.
pub async fn transform_tickets_response(
    request: &DecompositionStageExecutionRequest,
    mut result: DecompositionStageExecutionResult,
    store: &ArtifactStore,
) -> Result<DecompositionStageExecutionResult, PlanningError> {
    if result.record.name != StageName::Tickets || result.self_lint_exhaustion.is_some() {
        return Ok(result);
    }
    let tree_ref = result
        .artifacts
        .get(DECOMPOSITION_TREE_ARTIFACT)
        .cloned()
        .ok_or_else(|| {
            PlanningError::Validation(
                "successful tickets completion carries no decomposition-tree.v1 artifact"
                    .to_owned(),
            )
        })?;
    let namespace = ticket_namespace(request.program.id);
    let envelope_budget_usd = request.program.budgets.cost_usd;
    let prd_bytes = store
        .get(&request.prd_ref)
        .await?
        .ok_or_else(|| PlanningError::MissingArtifact(request.prd_ref.clone()))?;
    let prd = String::from_utf8(prd_bytes.content)
        .map_err(|_| PlanningError::Validation("ratified PRD is not UTF-8".to_owned()))?;
    let p0_requirements = prd_lint::p0_requirements(&prd);
    let named_invariants = declared_invariant_ids(&prd);
    let (tree_index, members) = load_gate_d_members(store, &tree_ref).await;
    let findings = validate_gate_d(
        &tree_index,
        &members,
        &namespace,
        envelope_budget_usd,
        &p0_requirements,
        named_invariants.as_deref(),
    );
    // A stale `gate-d-violations.v1` key can only reach this point if a
    // caller bypassed `execute_tickets_stage`'s own consumption of the key
    // on retry; either way, the transformer is the sole authority over the
    // key going forward.
    result.artifacts.remove(GATE_D_VIOLATIONS_ARTIFACT);
    if findings.is_empty() {
        result.record.defects = None;
        return Ok(result);
    }
    let violations_ref = put_json(store, &findings).await?;
    result.artifacts.insert(
        GATE_D_VIOLATIONS_ARTIFACT.to_owned(),
        violations_ref.clone(),
    );
    result.record.defects = Some(findings);
    result.record.artifacts = Some(vec![tree_ref, violations_ref]);
    Ok(result)
}

/// The ratified PRD's named-invariant ids, or `None` when the PRD
/// declares no `Named invariants:` section (MAMBO-3-62's recorded skip):
/// the exact opt-in signal the stamping rules key off
/// ([`invariant_stamp_findings`]). Malformed entries are PRD004 findings
/// at Gate P and are never honored here.
fn declared_invariant_ids(prd: &str) -> Option<Vec<String>> {
    prd_lint::named_invariants(prd)
        .map(|invariants| invariants.into_iter().map(|entry| entry.id).collect())
}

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
    named_invariants: Option<&[String]>,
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
    violations.extend(invariant_stamp_findings(named_invariants, &tree.files));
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

// Retained solely to replay recorded legacy stage responses.
const DESIGN_VERIFY_MAX_HOLDS: u32 = 5;

fn design_verify_defects(defects: &[String]) -> bool {
    let prefix = format!("{DESIGN_VERIFY_GATE}: ");
    !defects.is_empty() && defects.iter().all(|defect| defect.starts_with(&prefix))
}

pub async fn execute_decomposition_stage<G: AccountedGatewayInvoker>(
    request: DecompositionStageExecutionRequest,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<DecompositionStageExecutionResult, PlanningError> {
    if request.mode == DecompositionMode::Legacy
        && !matches!(
            request.name,
            StageName::IntakeClassify | StageName::ContextSnapshot
        )
    {
        return Err(PlanningError::Validation(
            "legacy decomposition stages must be replayed from recorded completions".to_owned(),
        ));
    }
    match request.name {
        StageName::ContextSnapshot | StageName::Critique | StageName::Revise => {
            let name = request.name;
            let revise_context = match name {
                StageName::Revise => Some(architecture_instruction()),
                _ => None,
            };
            let result = match revise_context.as_deref() {
                Some(instruction) => {
                    let mut invoker = InstructionInvoker {
                        inner: gateway,
                        instruction: instruction.to_owned(),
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
                }
                None => {
                    workflow::execute_stage(
                        planning_view(&request),
                        gateway,
                        telemetry,
                        workflow_span,
                        request_ref,
                        store,
                    )
                    .await?
                }
            };
            let mut artifacts = result.artifacts;
            let record = result.record;
            // The frozen revise contract emits `plan.v1`; on the
            // decomposition run that document is the architecture spec, so
            // the logical spec handle follows every revision.
            if name == StageName::Revise
                && let Some(plan_ref) = artifacts.get("plan.v1").cloned()
            {
                artifacts.insert(ARCHITECTURE_SPEC_ARTIFACT.to_owned(), plan_ref);
            }
            Ok(DecompositionStageExecutionResult {
                record,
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
    let started_at = Utc::now();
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
    let started_at = Utc::now();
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
    let output = accounted.output.ok_or_else(|| {
        let detail = accounted.report.taxonomy.map_or_else(
            || "architecture stage has no output".to_owned(),
            |taxonomy| format!("stage-failure ({taxonomy:?}): architecture stage has no output"),
        );
        PlanningError::Validation(detail)
    })?;
    let output_ref = put_bytes(store, output.as_bytes(), MEDIA_TYPE_MARKDOWN).await?;
    // The one spec document maps to its own logical handle and to the
    // planning-loop handle the frozen critique/revise contracts consume.
    for logical in &contract.expected_outputs {
        artifacts.insert(logical.clone(), output_ref.clone());
    }
    artifacts.insert(ARCHITECTURE_SPEC_ARTIFACT.to_owned(), output_ref.clone());
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);
    let defects = workflow::named_defects(&output);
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
    let started_at = Utc::now();
    let mut contract = load_contract(&request.invocation.contract_root, StageName::Tickets)?;
    contract.request_id = request.program.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    // The ratified PRD joins the spec as a decomposition input: the
    // traceability map must cover its P0 requirements.
    push_input(&mut contract, "ratified-prd", "prd.v1");
    let mut artifacts = request.artifacts;
    // A durable Gate-D retry (one post-stage retry is authorized) carries
    // its persisted canonical violation JSON through the existing
    // artifact-map plumbing; consume and validate it here, through the
    // existing `violations_context` rework path, and remove the consumed
    // key before any new tree is emitted so it never leaks into an
    // unrelated stage's artifact map.
    let gate_d_retry_context = match artifacts.remove(GATE_D_VIOLATIONS_ARTIFACT) {
        Some(reference) => {
            let bytes = store
                .get(&reference)
                .await?
                .ok_or_else(|| PlanningError::MissingArtifact(reference.clone()))?;
            let violations: Vec<String> = serde_json::from_slice(&bytes.content).map_err(|e| {
                PlanningError::Validation(format!(
                    "{GATE_D_VIOLATIONS_ARTIFACT} is not a JSON string array: {e}"
                ))
            })?;
            Some(violations.join("\n"))
        }
        None => None,
    };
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
    let named_invariants = prd_lint::named_invariants(&prd);
    let invariant_ids: Option<Vec<String>> = named_invariants
        .as_ref()
        .map(|invariants| invariants.iter().map(|entry| entry.id.clone()).collect());
    let stamping_invariants: &[prd_lint::NamedInvariant] =
        named_invariants.as_deref().unwrap_or(&[]);
    let namespace = ticket_namespace(request.program.id);
    let envelope_budget_usd = request.program.budgets.cost_usd;
    let _span = stage_span(telemetry, workflow_span, request_ref, &contract);

    let mut iterations = 0_u32;
    let mut violations_context: Option<String> = gate_d_retry_context;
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
                stamping_invariants,
                violations_context.as_deref(),
                request.rejection_note.as_deref(),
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
        match lint_decomposition_output(
            &output,
            &namespace,
            envelope_budget_usd,
            &p0_requirements,
            invariant_ids.as_deref(),
        ) {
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
                    started_at,
                    Utc::now(),
                    StageRecordContent {
                        artifacts: recorded,
                        defects: Vec::new(),
                        invocations: all_invocations,
                        pre_failure: None,
                    },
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
                if iterations >= SELF_LINT_MAX_ATTEMPTS || has_unfixable_config_defect(&violations)
                {
                    // Exhaustion (or unfixable repo-config defect): record the
                    // final refusal with its defects; nothing refusable reaches
                    // the artifact map.
                    report.attempts = attempts_total;
                    report.format_repairs = repairs_total;
                    let planning_record = record(
                        &contract,
                        report,
                        started_at,
                        Utc::now(),
                        StageRecordContent {
                            artifacts: Vec::new(),
                            defects: violations.clone(),
                            invocations: all_invocations,
                            pre_failure: None,
                        },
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

fn has_unfixable_config_defect(violations: &[String]) -> bool {
    violations.iter().any(|violation| {
        violation.contains("TKT015")
            && violation.contains("maps to no registered verification profile")
    })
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
    let started_at = Utc::now();
    let pre_failure = (contract.kind == StageKind::Probabilistic
        && accounting.model_invocations.is_empty())
    .then(|| {
        if detail == workflow::DAILY_CEILING_DEFECT || detail.starts_with("stage-failure (Budget") {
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
    let started_at = Utc::now();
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

/// The machine's strict decode of a completed, non-self-lint-exhausted
/// Tickets response's Gate-D encoding (the existing-fields encoding
/// [`transform_tickets_response`] is the sole writer of).
#[derive(Debug, Clone, PartialEq, Eq)]
enum GateDOutcome {
    Pass,
    Failure { violations: Vec<String> },
}

/// Strictly decodes a completed Tickets response's Gate-D outcome from the
/// existing fields the shared transformer encodes it through. Rejects
/// malformed, untransformed, or contradictory encodings instead of
/// inferring intent (e.g. a stale `gate-d-violations.v1` artifact-map key
/// left behind by a bypassed transformer, with `StageRecord.defects` left
/// empty, decodes to neither variant and is refused). On a failure
/// encoding, the `gate-d-violations.v1` reference must equal the
/// repository digest ([`artifact_store::digest`]) of the canonical JSON
/// encoding of `StageRecord.defects` (`transform_tickets_response`'s own
/// `put_json(&findings)` call computes the reference this way) — a
/// persisted reference that does not match its co-persisted defects is a
/// contradictory encoding, not a passable one, even though both fields are
/// independently well-formed.
fn decode_gate_d_outcome(
    artifacts: &BTreeMap<String, String>,
    record: &StageRecord,
) -> Result<GateDOutcome, PlanningError> {
    let tree_ref = artifacts.get(DECOMPOSITION_TREE_ARTIFACT).cloned();
    let violations_ref = artifacts.get(GATE_D_VIOLATIONS_ARTIFACT).cloned();
    let defects = record.defects.clone().unwrap_or_default();
    let record_artifacts = record.artifacts.clone().unwrap_or_default();
    match (defects.is_empty(), violations_ref) {
        (true, None) => {
            let tree_ref = tree_ref.ok_or_else(|| {
                PlanningError::Validation(
                    "untransformed tickets response: no decomposition-tree.v1 artifact".to_owned(),
                )
            })?;
            if record_artifacts.first() != Some(&tree_ref) {
                return Err(PlanningError::Validation(
                    "gate-d pass does not record the validated tree-index digest first".to_owned(),
                ));
            }
            Ok(GateDOutcome::Pass)
        }
        (false, Some(violations_ref)) => {
            let tree_ref = tree_ref.ok_or_else(|| {
                PlanningError::Validation(
                    "gate-d failure carries no decomposition-tree.v1 artifact".to_owned(),
                )
            })?;
            if record_artifacts != [tree_ref.clone(), violations_ref.clone()] {
                return Err(PlanningError::Validation(
                    "gate-d failure does not record the exact [tree, violations] artifact pair"
                        .to_owned(),
                ));
            }
            if canonicalize(defects.clone()) != defects {
                return Err(PlanningError::Validation(
                    "gate-d defects are not canonical (sorted, deduplicated): a \
                     digest-consistent but noncanonical violation array is not a passable \
                     encoding"
                        .to_owned(),
                ));
            }
            let expected_violations_bytes = serde_json::to_vec(&defects).map_err(|e| {
                PlanningError::Validation(format!("gate-d defects do not serialize: {e}"))
            })?;
            let expected_violations_ref = artifact_store::digest(&expected_violations_bytes);
            if violations_ref != expected_violations_ref {
                return Err(PlanningError::Validation(
                    "gate-d-violations.v1 does not equal the repository digest of the \
                     canonical JSON StageRecord.defects: contradictory persisted retry \
                     context"
                        .to_owned(),
                ));
            }
            Ok(GateDOutcome::Failure {
                violations: defects,
            })
        }
        _ => Err(PlanningError::Validation(
            "malformed, untransformed, or contradictory gate-d tickets encoding".to_owned(),
        )),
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
    design_verify_holds: u32,
    final_critique_defects: Vec<String>,
    /// Spend accrued by the chain's earlier runs; constant over this run.
    prior_model_spend_usd: f64,
    /// Spend accrued by this run's own stages.
    model_spend_usd: f64,
    outcome: Option<EvidenceOutcome>,
    /// Durable Gate-D retry state: reconstructed solely by replaying
    /// journaled completed responses through `apply` (no machine
    /// serialization, no extra journal operation). `true` once the one
    /// authorized post-stage Tickets retry has been requested; a second
    /// Gate-D failure thereafter escalates instead of retrying again.
    gate_d_retry_requested: bool,
    /// Gate D human-rejection note (MAMBO-3-47): constant over the run,
    /// surfaced to the tickets stage through its execution request.
    rejection_note: Option<String>,
    mode: DecompositionMode,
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
            operator_guidance: None,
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
            design_verify_holds: 0,
            final_critique_defects: Vec::new(),
            prior_model_spend_usd: request.prior_model_spend_usd.max(0.0),
            model_spend_usd: 0.0,
            outcome: None,
            gate_d_retry_requested: false,
            rejection_note: request.rejection_note,
            mode: request.mode,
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
            rejection_note: self.rejection_note.clone(),
            mode: self.mode,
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
        // Every `execute_*_stage` function receives the running artifact
        // map as its own `request.artifacts` and returns it back
        // (augmented) as `result.artifacts`, so replacing wholesale (not
        // merging) lets a stage *remove* a stale key — the Gate-D retry
        // path's `execute_tickets_stage` consumes and removes
        // `gate-d-violations.v1` from its own copy before a passing
        // retry's tree is emitted, and that removal must stick.
        self.artifacts = result.artifacts;
        if let Some(decision) = result.policy_decision {
            self.decisions.push(decision);
        }
        let verdict = result.record.verdict;
        let defects = result.record.defects.clone().unwrap_or_default();
        self.add_record_spend(&result.record);
        let self_lint_exhaustion = result.self_lint_exhaustion.clone();
        let gate_d_outcome = (expected == StageName::Tickets && self_lint_exhaustion.is_none())
            .then(|| decode_gate_d_outcome(&self.artifacts, &result.record))
            .transpose()?;
        self.stages.push(result.record);
        self.phase = match expected {
            StageName::IntakeClassify => Phase::Snapshot,
            StageName::ContextSnapshot => Phase::Architecture,
            StageName::Architect | StageName::Revise => {
                if self.mode == DecompositionMode::Legacy && design_verify_defects(&defects) {
                    self.final_critique_defects = defects;
                    self.design_verify_holds += 1;
                    if self.design_verify_holds >= DESIGN_VERIFY_MAX_HOLDS {
                        self.outcome = Some(escalated(
                            DESIGN_VERIFY_GATE,
                            self.design_verify_holds,
                            self.final_critique_defects.clone(),
                        ));
                        Phase::Terminal
                    } else {
                        Phase::Revise
                    }
                } else {
                    Phase::Critique
                }
            }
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
                match self_lint_exhaustion {
                    Some(exhaustion) => {
                        self.outcome = Some(escalated(
                            DECOMPOSITION_LINT_GATE,
                            exhaustion.iterations,
                            exhaustion.defects,
                        ));
                        Phase::Terminal
                    }
                    None => match gate_d_outcome.expect("gate-d outcome computed for tickets") {
                        GateDOutcome::Pass => {
                            self.outcome = Some(pending());
                            Phase::Terminal
                        }
                        GateDOutcome::Failure { violations } => {
                            if self.gate_d_retry_requested {
                                self.outcome = Some(escalated(GATE_D_MACHINE_GATE, 2, violations));
                                Phase::Terminal
                            } else {
                                self.gate_d_retry_requested = true;
                                // The one authorized durable retry: the
                                // next `stage_request` re-requests Tickets,
                                // carrying the persisted violation
                                // reference forward through the artifact
                                // map `execute_tickets_stage` consumes.
                                Phase::Decomposition
                            }
                        }
                    },
                }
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
        let _ = validate_terminal_decomposition_envelope_for_mode(&envelope, self.mode)?;
        Ok(envelope)
    }
}

/// Validates the decomposition run's terminal envelope: pinned workflow
/// and policy versions, decomposition topology (ADR-0012: no standalone
/// human gate, so the tickets stage immediately follows critique GO; a
/// design-verify refusal routes architect/revise directly to revise before
/// general critique), then the declared-schema
/// validation every appended envelope passes. This compatibility entry point
/// validates historical legacy topology; new runs must pass their mode to
/// [`validate_terminal_decomposition_envelope_for_mode`].
pub fn validate_terminal_decomposition_envelope(
    envelope: &EvidenceEnvelope,
) -> Result<Vec<u8>, PlanningError> {
    validate_terminal_decomposition_envelope_for_mode(envelope, DecompositionMode::Legacy)
}

/// Validates a decomposition envelope using the originating run's topology.
pub fn validate_terminal_decomposition_envelope_for_mode(
    envelope: &EvidenceEnvelope,
    mode: DecompositionMode,
) -> Result<Vec<u8>, PlanningError> {
    if envelope.provenance.workflow_version != DECOMPOSITION_WORKFLOW_VERSION
        || envelope.provenance.policy_version != POLICY_VERSION
    {
        return Err(PlanningError::Validation(
            "incorrect workflow or policy version".to_owned(),
        ));
    }
    let tickets_indices: Vec<usize> = envelope
        .stages
        .iter()
        .enumerate()
        .filter(|(_, stage)| stage.name == StageName::Tickets)
        .map(|(index, _)| index)
        .collect();
    for (index, stage) in envelope.stages.iter().enumerate() {
        // The *first* tickets stage must immediately follow critique GO
        // (ADR-0012: no standalone human gate); a Gate-D retry's tickets
        // stage instead follows its own failed predecessor, checked below.
        if stage.name == StageName::Tickets
            && tickets_indices.first() == Some(&index)
            && !index
                .checked_sub(1)
                .and_then(|i| envelope.stages.get(i))
                .is_some_and(|p| p.name == StageName::Critique && p.verdict == StageVerdict::Go)
        {
            return Err(PlanningError::Validation(
                "tickets must immediately follow critique GO".to_owned(),
            ));
        }
        if mode == DecompositionMode::Legacy
            && matches!(stage.name, StageName::Architect | StageName::Revise)
            && design_verify_defects(stage.defects.as_deref().unwrap_or_default())
        {
            let followed_by_revise = envelope
                .stages
                .get(index + 1)
                .is_some_and(|next| next.name == StageName::Revise);
            let terminal_design_escalation = index + 1 == envelope.stages.len()
                && envelope.outcome.status == OutcomeStatus::Escalated
                && envelope
                    .outcome
                    .escalation
                    .as_ref()
                    .is_some_and(|escalation| escalation.gate == DESIGN_VERIFY_GATE);
            if !followed_by_revise && !terminal_design_escalation {
                return Err(PlanningError::Validation(
                    "design-verify refusal must be followed by revise or its bounded escalation"
                        .to_owned(),
                ));
            }
        } else if stage.name == StageName::Revise
            && !envelope
                .stages
                .get(index + 1)
                .is_some_and(|next| next.name == StageName::Critique)
        {
            return Err(PlanningError::Validation(
                "verified revise must be followed by critique".to_owned(),
            ));
        }
    }
    validate_gate_d_topology(envelope, &tickets_indices)?;
    let bytes =
        serde_json::to_vec(envelope).map_err(|e| PlanningError::Validation(e.to_string()))?;
    evidence::validate_declared(&bytes).map_err(|e| PlanningError::Validation(e.to_string()))?;
    Ok(bytes)
}

/// A Tickets `StageRecord` is self-lint-exhausted iff its recorded
/// artifacts are empty (`execute_tickets_stage`'s exhaustion branch emits
/// nothing refusable); otherwise its Gate-D encoding is either a pass
/// (empty defects, one or more recorded artifacts, the tree-index digest
/// first) or a failure (non-empty defects, exactly the `[tree, violations]`
/// artifact pair).
fn tickets_gate_d_state(stage: &StageRecord) -> Result<Option<bool>, PlanningError> {
    let artifacts = stage.artifacts.clone().unwrap_or_default();
    let defects_empty = stage.defects.as_deref().unwrap_or_default().is_empty();
    if artifacts.is_empty() {
        // Self-lint exhaustion: not a Gate-D state at all.
        return Ok(None);
    }
    match (defects_empty, artifacts.len()) {
        (true, _) => Ok(Some(true)),
        (false, 2) => Ok(Some(false)),
        _ => Err(PlanningError::Validation(
            "tickets stage carries a malformed gate-d artifact encoding".to_owned(),
        )),
    }
}

/// The two terminals a Gate-D retry that produced no Gate-D state at all
/// may be packaged with (MAMBO-3-65 §2.1): `Escalated` at
/// `decomposition-lint` for a self-lint-exhausted retry, `Abandoned` for
/// a failed (transport-level) one. Both record shapes persist as empty
/// artifacts and are therefore indistinguishable to
/// [`tickets_gate_d_state`]; the recorded outcome is the discriminator
/// the evidence itself carries, so the validator binds on it.
fn no_gate_d_retry_terminal(outcome: &EvidenceOutcome) -> bool {
    match outcome.status {
        OutcomeStatus::Abandoned => true,
        OutcomeStatus::Escalated => outcome
            .escalation
            .as_ref()
            .is_some_and(|escalation| escalation.gate == DECOMPOSITION_LINT_GATE),
        _ => false,
    }
}

/// Validates the decomposition run's Gate-D retry topology
/// independently of the machine that produced it (defense in depth):
///
/// - A `tickets` record carrying no Gate-D state (a self-lint exhaustion
///   or a failed — transport-level — tickets stage) is either the run's
///   only `tickets` record, or the one authorized retry immediately
///   following a Gate-D failure, in which case the terminal it is
///   packaged with must be the one the machine computes for it
///   (MAMBO-3-65 §2.1).
/// - Exactly one Gate-D `tickets` record is valid only when it passed,
///   with a `Pending` outcome; an unretried Gate-D failure is refused
///   whatever outcome it was packaged with.
/// - Exactly two Gate-D `tickets` records are valid only when they are
///   adjacent, the first failed, and either the second passed (outcome
///   `Pending`) or the second failed too (outcome `Escalated` at
///   `gate-d-machine`).
/// - Three or more Gate-D `tickets` records are always refused (only one
///   durable retry is authorized).
fn validate_gate_d_topology(
    envelope: &EvidenceEnvelope,
    tickets_indices: &[usize],
) -> Result<(), PlanningError> {
    let mut gate_d_indices = Vec::new();
    let mut self_lint_indices = Vec::new();
    for &index in tickets_indices {
        match tickets_gate_d_state(&envelope.stages[index])? {
            Some(_) => gate_d_indices.push(index),
            None => self_lint_indices.push(index),
        }
    }
    // A record with no Gate-D state at all (a self-lint exhaustion or a
    // failed-stage tickets record) is never a Gate-D *history* member: it
    // is admissible in exactly two shapes (MAMBO-3-65 §2.1), as the run's
    // only tickets record, or as the one authorized retry immediately
    // following a Gate-D failure — `⟨fail, exhausted⟩` terminating
    // `Escalated` at `decomposition-lint` and `⟨fail, failed⟩`
    // terminating `Abandoned`. Any other mixed or extra history (two
    // self-lint records, a no-Gate-D record ahead of a Gate-D one, a
    // retry of a *passing* record) stays refused, fail closed.
    if !self_lint_indices.is_empty() {
        let authorized_retry = match (
            tickets_indices.len(),
            gate_d_indices.as_slice(),
            self_lint_indices.as_slice(),
        ) {
            (2, [failure], [retry]) => {
                *retry == *failure + 1
                    && tickets_gate_d_state(&envelope.stages[*failure])? == Some(false)
                    && no_gate_d_retry_terminal(&envelope.outcome)
            }
            _ => false,
        };
        return if tickets_indices.len() == 1 || authorized_retry {
            Ok(())
        } else {
            Err(PlanningError::Validation(
                "a tickets record carrying no gate-d state must be the run's only tickets \
                 record, or the authorized retry of a gate-d failure terminating abandoned \
                 or escalated at decomposition-lint"
                    .to_owned(),
            ))
        };
    }
    match gate_d_indices.as_slice() {
        [] => Ok(()),
        [only] => {
            if tickets_gate_d_state(&envelope.stages[*only])? == Some(true) {
                if envelope.outcome.status == OutcomeStatus::Pending {
                    Ok(())
                } else {
                    Err(PlanningError::Validation(
                        "a passing gate-d tickets stage must terminate Pending".to_owned(),
                    ))
                }
            } else {
                Err(PlanningError::Validation(
                    "an unretried gate-d failure cannot be the run's terminal tickets record"
                        .to_owned(),
                ))
            }
        }
        [first, second] => {
            if *second != *first + 1 {
                return Err(PlanningError::Validation(
                    "a gate-d tickets retry must immediately follow its failed predecessor"
                        .to_owned(),
                ));
            }
            if tickets_gate_d_state(&envelope.stages[*first])? != Some(false) {
                return Err(PlanningError::Validation(
                    "a gate-d tickets retry must be preceded by a valid gate-d failure".to_owned(),
                ));
            }
            match tickets_gate_d_state(&envelope.stages[*second])? {
                Some(true) => {
                    if envelope.outcome.status == OutcomeStatus::Pending {
                        Ok(())
                    } else {
                        Err(PlanningError::Validation(
                            "a successful gate-d retry must terminate Pending".to_owned(),
                        ))
                    }
                }
                Some(false) => {
                    let valid = envelope.outcome.status == OutcomeStatus::Escalated
                        && envelope
                            .outcome
                            .escalation
                            .as_ref()
                            .is_some_and(|escalation| escalation.gate == GATE_D_MACHINE_GATE);
                    if valid {
                        Ok(())
                    } else {
                        Err(PlanningError::Validation(
                            "a repeated gate-d failure must escalate at gate-d-machine".to_owned(),
                        ))
                    }
                }
                None => unreachable!("gate_d_indices only names Gate-D states"),
            }
        }
        _ => Err(PlanningError::Validation(
            "a decomposition run may carry at most one gate-d tickets retry".to_owned(),
        )),
    }
}

pub async fn run_decomposition_local<G: AccountedGatewayInvoker>(
    request: DecompositionRequest,
    runtime: &TrustedRuntimeConfig,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    store: &ArtifactStore,
) -> Result<EvidenceEnvelope, PlanningError> {
    if request.mode == DecompositionMode::Legacy {
        return Err(PlanningError::Validation(
            "legacy decomposition requires recorded completions and the original engine".to_owned(),
        ));
    }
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
            // The shared production transformer runs before a successful
            // Tickets response ever reaches `DecompositionMachine::apply`,
            // exactly as the journaled `ProgramStageService` path applies
            // it before the completed response is journaled or returned.
            Ok(result) => match transform_tickets_response(&stage_request, result, store).await {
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
            },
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
        DECOMPOSITION_TREE_ARTIFACT, DECOMPOSITION_TREE_SCHEMA_VERSION,
        DECOMPOSITION_WORKFLOW_VERSION, DecompositionFailedStage, DecompositionMachine,
        DecompositionRequest, DecompositionStageExecutionResponse,
        DecompositionStageExecutionResult, DecompositionTreeIndex, GATE_D_MACHINE_GATE,
        GATE_D_VIOLATIONS_ARTIFACT, GateDReadOutcome, SelfLintExhaustion, declared_invariant_ids,
        decomposition_failed_stage, decomposition_instruction, has_unfixable_config_defect,
        invariant_stamp_findings, lint_decomposition_output, parse_tree, prd_lint,
        ticket_namespace, validate_gate_d, validate_terminal_decomposition_envelope,
    };
    use crate::workflow::TrustedRuntimeConfig;
    use chrono::Utc;
    use contracts::{
        OutcomeStatus, PreInvocationFailure, ProgramRequestEnvelope, RiskTier, StageKind,
        StageName, StageRecord, StageVerdict, VerdictKind,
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
            local_publish_repository: None,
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
                rejection_note: None,
                mode: super::DecompositionMode::Standard,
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

    #[test]
    fn budget_no_output_is_recorded_as_budget_admission_not_dispatch_timeout() {
        let mut machine = machine(4.0);
        machine.stage_request().expect("intake request");
        machine
            .apply_response(completed(seed_result()))
            .expect("intake applies");
        machine.stage_request().expect("snapshot request");
        machine
            .apply_response(completed(snapshot_result()))
            .expect("snapshot applies");
        let request = machine.stage_request().expect("architect request");
        let failed = decomposition_failed_stage(
            &request,
            "stage-failure (BudgetAdmissionRefused): architecture stage has no output".to_owned(),
            stage_runner::GatewayAccounting::default(),
        )
        .expect("failed stage");
        assert_eq!(
            failed.record.pre_invocation_failure,
            Some(PreInvocationFailure::BudgetAdmissionRefused)
        );
        assert_eq!(failed.record.defects, Some(vec![failed.detail]));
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

    /// Builds a Gate-D-transformed Tickets completion exactly as
    /// `transform_tickets_response` would encode it: a self-lint
    /// exhaustion carries no recorded artifacts (nothing refusable is
    /// emitted), a pass records the tree-index digest first with empty
    /// defects, and a Gate-D failure records exactly the `[tree,
    /// violations]` artifact pair with the violation array as defects.
    fn tickets_result(exhaustion: Option<SelfLintExhaustion>) -> DecompositionStageExecutionResult {
        let mut value = result(record(
            StageName::Tickets,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            None,
        ));
        value.record.artifacts = Some(Vec::new());
        if exhaustion.is_none() {
            value.artifacts = BTreeMap::from([
                ("tickets.v1".to_owned(), digest(0x06)),
                (DECOMPOSITION_TREE_ARTIFACT.to_owned(), digest(0x06)),
            ]);
            value.record.artifacts = Some(vec![digest(0x06)]);
        }
        value.self_lint_exhaustion = exhaustion;
        value
    }

    /// A Gate-D failure completion: the exact field encoding
    /// `transform_tickets_response` produces for an independent-validation
    /// failure.
    fn gate_d_failed_tickets_result(violations: Vec<String>) -> DecompositionStageExecutionResult {
        // The violations reference must be the real repository digest of
        // the canonical JSON encoding of the defects array, exactly as
        // `transform_tickets_response`'s `put_json(&findings)` call
        // computes it (`decode_gate_d_outcome` independently verifies
        // this binding) — never a placeholder sentinel digest.
        let violations_ref =
            artifact_store::digest(&serde_json::to_vec(&violations).expect("violations serialize"));
        let mut value = result(record(
            StageName::Tickets,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            Some(violations.clone()),
        ));
        value.artifacts = BTreeMap::from([
            (DECOMPOSITION_TREE_ARTIFACT.to_owned(), digest(0x06)),
            (
                super::GATE_D_VIOLATIONS_ARTIFACT.to_owned(),
                violations_ref.clone(),
            ),
        ]);
        value.record.artifacts = Some(vec![digest(0x06), violations_ref]);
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

    #[test]
    fn standard_mode_does_not_route_legacy_prefixed_defects_to_the_retired_gate() {
        let mut machine = machine(0.0);
        let mut architect = architect_result();
        architect.record.defects = Some(vec!["design-verify: a named defect".to_owned()]);
        let mut revise = revise_result();
        revise.record.defects = Some(vec!["design-verify: another named defect".to_owned()]);
        for result in [
            seed_result(),
            snapshot_result(),
            architect,
            critique_result(StageVerdict::Hold),
            revise,
            critique_result(StageVerdict::Go),
            tickets_result(None),
        ] {
            machine.stage_request().expect("expected stage");
            machine.apply_response(completed(result)).expect("applies");
        }
        let envelope = machine.finish().expect("standard envelope validates");
        super::validate_terminal_decomposition_envelope_for_mode(
            &envelope,
            super::DecompositionMode::Standard,
        )
        .expect("standard validation");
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

    #[test]
    fn the_architecture_prompt_requires_no_formal_declaration() {
        let instruction = super::architecture_instruction();
        assert!(!instruction.contains("design-manifest.v1"));
        assert!(!instruction.contains("FORMAL"));
        assert!(instruction.contains("Build Order Rationale"));
        assert!(instruction.contains("pinned epic-brief input is the binding product authority"));
    }

    /// MAMBO-3-63 AC2 (exhaustion half): a design-verify refusal routes
    /// through the architecture revise loop, and exhausting that bounded
    /// loop escalates with the design-verify findings named as the
    /// defects — the operator sees which step refused and why, and no
    /// ticket is ever written.
    #[test]
    fn design_verify_exhaustion_escalates_naming_the_step() {
        let defects = || {
            Some(vec![
                "design-verify: DV009: the pinned checker refuted component \"ledger\"'s design \
                 spec `Ledger`; the counterexample trace is the remedy input"
                    .to_owned(),
            ])
        };
        let mut machine = machine(0.0);
        machine.mode = super::DecompositionMode::Legacy;
        for result in [seed_result(), snapshot_result()] {
            machine.stage_request();
            machine.apply_response(completed(result)).expect("applies");
        }
        let mut architect = architect_result();
        architect.record.defects = defects();
        machine.stage_request();
        machine
            .apply_response(completed(architect))
            .expect("first refusal applies");
        assert_eq!(machine.next_stage(), Some(StageName::Revise));
        for hold in 2..=5 {
            let mut revise = revise_result();
            revise.record.defects = defects();
            machine.stage_request();
            machine
                .apply_response(completed(revise))
                .expect("revise refusal applies");
            if hold < 5 {
                assert_eq!(machine.next_stage(), Some(StageName::Revise));
            }
        }
        assert!(
            machine.next_stage().is_none(),
            "an exhausted loop never dispatches decomposition"
        );
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().unwrap();
        assert_eq!(
            escalation.gate, "design-verify",
            "the exhausted loop escalates at the step that refused"
        );
        assert_eq!(escalation.iterations, 5);
        assert!(
            escalation.defects[0].starts_with("design-verify: DV009:"),
            "{:?}",
            escalation.defects
        );
        assert!(
            !envelope
                .stages
                .iter()
                .any(|stage| stage.name == StageName::Tickets),
            "no decomposition stage runs behind a refused design"
        );
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    /// General critique holds and deterministic design-verify refusals spend
    /// independent budgets. A formal refusal on a revise therefore receives
    /// its own next revise even after critique has already held twice.
    #[test]
    fn a_design_verify_hold_is_not_starved_by_critique_holds() {
        let refused_revise = || {
            let mut value = revise_result();
            value.record.defects = Some(vec![
                "design-verify: DV008: component \"ledger\" is behaviorally responsible for \
                 INV-2, but no checked property of its spec `Ledger` names it"
                    .to_owned(),
            ]);
            value
        };
        let mut machine = machine(0.0);
        machine.mode = super::DecompositionMode::Legacy;
        for result in [seed_result(), snapshot_result(), architect_result()] {
            machine.stage_request();
            machine.apply_response(completed(result)).expect("applies");
        }
        // The model spends one critique hold on its own judgment.
        for _ in 0..1 {
            machine.stage_request();
            machine
                .apply_response(completed(critique_result(StageVerdict::Hold)))
                .expect("applies");
            assert_eq!(machine.next_stage(), Some(StageName::Revise));
            machine.stage_request();
            machine
                .apply_response(completed(revise_result()))
                .expect("applies");
        }
        // The next critique hold requests revise; deterministic verification
        // on that revise refuses before another critique call is spent.
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Hold)))
            .expect("second critique applies");
        assert_eq!(machine.next_stage(), Some(StageName::Revise));
        machine.stage_request();
        machine
            .apply_response(completed(refused_revise()))
            .expect("design refusal applies");
        assert_eq!(
            machine.next_stage(),
            Some(StageName::Revise),
            "a first design-verify hold revises under its independent budget"
        );
        machine.stage_request();
        machine
            .apply_response(completed(revise_result()))
            .expect("healed revise applies");
        assert_eq!(machine.next_stage(), Some(StageName::Critique));
        machine.stage_request();
        machine
            .apply_response(completed(critique_result(StageVerdict::Go)))
            .expect("critique GO applies");
        assert_eq!(machine.next_stage(), Some(StageName::Tickets));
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
            lint_decomposition_output(&conforming_tree(), "MAMBO-785", 40.0, &[], None)
                .expect("conforming tree lints clean");
        assert_eq!(tree.files.len(), 2);
        assert_eq!(manifest.tickets.len(), 1);
    }

    #[test]
    fn lint_refuses_missing_manifest() {
        let output =
            format!("===FILE: tickets/MAMBO-785-01.md===\n{CONFORMING_TICKET}===END FILE===\n");
        let violations =
            lint_decomposition_output(&output, "MAMBO-785", 40.0, &[], None).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("is missing")));
    }

    #[test]
    fn lint_refuses_namespace_mismatch() {
        let violations =
            lint_decomposition_output(&conforming_tree(), "MAMBO-999", 40.0, &[], None)
                .unwrap_err();
        assert!(violations.iter().any(|v| v.contains("ticket_namespace")));
    }

    #[test]
    fn lint_refuses_title_id_mismatch() {
        let output = conforming_tree().replace(
            "# MAMBO-785-01 — Build the widget",
            "# MAMBO-785-02 — Build the widget",
        );
        let violations =
            lint_decomposition_output(&output, "MAMBO-785", 40.0, &[], None).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("H1 line")));
    }

    #[test]
    fn lint_refuses_undeclared_tree_file() {
        let output = format!(
            "{}===FILE: notes.md===\nstray\n===END FILE===\n",
            conforming_tree()
        );
        let violations =
            lint_decomposition_output(&output, "MAMBO-785", 40.0, &[], None).unwrap_err();
        assert!(violations.iter().any(|v| v.contains("not declared")));
    }

    #[test]
    fn lint_surfaces_ticket_rule_violations_with_location() {
        let output = conforming_tree().replace("- [ ] One criterion.", "No checkbox here.");
        let violations =
            lint_decomposition_output(&output, "MAMBO-785", 40.0, &[], None).unwrap_err();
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
            lint_decomposition_output(&conforming_tree(), "MAMBO-785", 40.0, &p0, None)
                .unwrap_err();
        assert!(violations.iter().any(|v| v.contains("DAG006")));
    }

    #[test]
    fn instruction_carries_rework_violations() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            &[],
            Some("tickets/MAMBO-785-01.md:1:1 TKT001 bad title"),
            None,
        );
        assert!(instruction.contains("SELF-LINT REWORK"));
        assert!(instruction.contains("TKT001 bad title"));
        assert!(instruction.contains("- P0: must exist."));
        assert!(instruction.contains("MAMBO-785-01"));
        assert!(!instruction.contains("OPERATOR REJECTION NOTE"));
    }

    /// MAMBO-8163-01-F2: every generated ticket must carry a one-line
    /// operator-facing summary immediately after `**Spec basis:**`; the
    /// deterministic instruction must state that literal requirement.
    #[test]
    fn instruction_requires_summary_line_after_spec_basis() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            &[],
            None,
            None,
        );
        let summary = "**Summary:** <one concise plain-English sentence, at most 120 characters>";
        let spec_basis = "exactly one **Spec basis:** line, immediately followed by";
        let spec_basis_at = instruction
            .find(spec_basis)
            .expect("contract requires exactly one **Spec basis:** line");
        let summary_at = instruction
            .find(summary)
            .expect("contract requires the literal **Summary:** line");
        assert!(summary_at > spec_basis_at);
    }

    /// MAMBO-3-47 AC3 seam: the Gate D rejection note appears verbatim in
    /// the tickets stage's deterministic instruction (its stage input),
    /// alongside — not instead of — any self-lint rework context.
    #[test]
    fn instruction_carries_gate_d_rejection_note() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            &[],
            None,
            Some("Split the parser ticket; MAMBO-785-02 hides two deliverables."),
        );
        assert!(instruction.contains("OPERATOR REJECTION NOTE (Gate D ratification"));
        assert!(
            instruction.contains("Split the parser ticket; MAMBO-785-02 hides two deliverables.")
        );
        assert!(!instruction.contains("SELF-LINT REWORK"));
    }

    /// MAMBO-3-66 AC5: the stamping directive — the marker, the entry
    /// shape, and every declared invariant id — reaches the tickets
    /// stage's deterministic instruction (its model prompt input).
    #[test]
    fn instruction_carries_the_invariant_stamping_directive() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            &fixture_invariants(),
            None,
            None,
        );
        assert!(instruction.contains("INVARIANT STAMPING"));
        assert!(instruction.contains("`Invariants:`"));
        assert!(instruction.contains("- INV-<N>"));
        assert!(instruction.contains("INV-1: The widget never vanishes."));
        assert!(instruction.contains("INV-2: The widget never duplicates."));
    }

    /// MAMBO-3-66 AC3 (instruction half): a program whose PRD declares no
    /// named invariants gets byte-identically the instruction it got
    /// before stamping existed.
    #[test]
    fn instruction_without_named_invariants_is_unchanged() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            &[],
            None,
            None,
        );
        assert!(!instruction.contains("INVARIANT STAMPING"));
        assert!(instruction.contains("black-box browser-only"));
        assert!(instruction.contains("CONTRACT-FIRST FAN-OUT"));
        assert!(instruction.ends_with(&format!(
            "parallel fan-out.{}",
            sandbox::committed_toolchain().planning_prompt_block()
        )));
    }

    /// Pipeline gap: a ticket whose acceptance criteria demand a
    /// verification-surface edit (test-command registration) without
    /// declaring the file under `Deliverable paths:` is undeliverable —
    /// the execution guard fail-closes the patch. The instruction must
    /// teach the decomposer the authorization rule.
    #[test]
    fn instruction_carries_the_verification_surface_authorization() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            &[],
            None,
            None,
        );
        assert!(instruction.contains("VERIFICATION-SURFACE AUTHORIZATION"));
        assert!(instruction.contains("`config/test-commands.v2.toml`"));
        assert!(instruction.contains("`Deliverable paths:`"));
    }

    // ---- invariant stamping (MAMBO-3-66) ----

    /// The two named invariants the stamping fixtures declare.
    fn fixture_invariants() -> Vec<prd_lint::NamedInvariant> {
        vec![
            prd_lint::NamedInvariant {
                line: 10,
                id: "INV-1".to_owned(),
                claim: "The widget never vanishes.".to_owned(),
                from: "P0: must exist.".to_owned(),
            },
            prd_lint::NamedInvariant {
                line: 11,
                id: "INV-2".to_owned(),
                claim: "The widget never duplicates.".to_owned(),
                from: "P0: must exist.".to_owned(),
            },
        ]
    }

    /// `CONFORMING_TICKET` carrying an `Invariants:` block stamping
    /// `stamps` (one id per line).
    fn stamped_ticket(stamps: &[&str]) -> String {
        let block = stamps
            .iter()
            .map(|id| format!("- {id}\n"))
            .collect::<String>();
        CONFORMING_TICKET.replacen(
            "## 3. Acceptance criteria",
            &format!("Invariants:\n{block}\n## 3. Acceptance criteria"),
            1,
        )
    }

    /// MAMBO-3-66 AC1 (machine half): a stamped, fully covering ticket set
    /// passes Gate D, and the in-stage self-lint agrees.
    #[test]
    fn gate_d_accepts_a_fully_covering_stamped_ticket_set() {
        let ticket = stamped_ticket(&["INV-1", "INV-2"]);
        let declared = ["INV-1".to_owned(), "INV-2".to_owned()];
        let index = GateDReadOutcome::Found(gate_d_index_for(&ticket, &conforming_manifest()));
        let members = gate_d_members(&ticket, &conforming_manifest());
        assert_eq!(
            validate_gate_d(
                &index,
                &members,
                "MAMBO-785",
                40.0,
                &[],
                Some(&declared[..]),
            ),
            Vec::<String>::new()
        );
        let output = format!(
            "===FILE: {TICKET_PATH}===\n{ticket}===END FILE===\n\
             ===FILE: {DAG_MANIFEST_PATH}===\n{}\n===END FILE===\n",
            conforming_manifest()
        );
        assert!(
            lint_decomposition_output(&output, "MAMBO-785", 40.0, &[], Some(&declared[..])).is_ok(),
            "the self-lint half agrees with Gate D"
        );
    }

    /// MAMBO-3-66 AC2: an unknown stamped id is a fail-closed Gate D
    /// defect naming the id.
    #[test]
    fn gate_d_rejects_an_unknown_stamped_invariant() {
        let ticket = stamped_ticket(&["INV-1", "INV-9"]);
        let declared = ["INV-1".to_owned()];
        let index = GateDReadOutcome::Found(gate_d_index_for(&ticket, &conforming_manifest()));
        let members = gate_d_members(&ticket, &conforming_manifest());
        let findings = validate_gate_d(
            &index,
            &members,
            "MAMBO-785",
            40.0,
            &[],
            Some(&declared[..]),
        );
        assert!(
            findings.iter().any(|finding| finding.contains("INV001")
                && finding.contains("INV-9")
                && finding.contains(TICKET_PATH)),
            "{findings:?}"
        );
    }

    /// MAMBO-3-66 AC2: a declared invariant no ticket stamps is a
    /// fail-closed Gate D defect naming the id. A stamp the frozen ticket
    /// lint refuses never counts as coverage.
    #[test]
    fn gate_d_rejects_an_uncovered_prd_invariant() {
        let ticket = stamped_ticket(&["INV-1"]);
        let declared = ["INV-1".to_owned(), "INV-2".to_owned()];
        let index = GateDReadOutcome::Found(gate_d_index_for(&ticket, &conforming_manifest()));
        let members = gate_d_members(&ticket, &conforming_manifest());
        let findings = validate_gate_d(
            &index,
            &members,
            "MAMBO-785",
            40.0,
            &[],
            Some(&declared[..]),
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("INV002") && finding.contains("INV-2")),
            "{findings:?}"
        );

        // A malformed stamp (`INV-002`) is a TKT018 intake finding and leaves
        // the invariant uncovered — never silently honored.
        let malformed = stamped_ticket(&["INV-1", "INV-002"]);
        let index = GateDReadOutcome::Found(gate_d_index_for(&malformed, &conforming_manifest()));
        let members = gate_d_members(&malformed, &conforming_manifest());
        let findings = validate_gate_d(
            &index,
            &members,
            "MAMBO-785",
            40.0,
            &[],
            Some(&declared[..]),
        );
        assert!(
            findings.iter().any(|finding| finding.contains("TKT018")),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("INV002") && finding.contains("INV-2")),
            "{findings:?}"
        );

        // A well-formed two-digit id (`INV-02`) still never normalizes to
        // `INV-2`: it triggers INV001 (undeclared) and INV002 (uncovered).
        let mismatched = stamped_ticket(&["INV-1", "INV-02"]);
        let index = GateDReadOutcome::Found(gate_d_index_for(&mismatched, &conforming_manifest()));
        let members = gate_d_members(&mismatched, &conforming_manifest());
        let findings = validate_gate_d(
            &index,
            &members,
            "MAMBO-785",
            40.0,
            &[],
            Some(&declared[..]),
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("INV001") && finding.contains("INV-02")),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("INV002") && finding.contains("INV-2")),
            "{findings:?}"
        );
    }

    /// MAMBO-3-66 AC3 (machine half): a program whose PRD declares no
    /// named invariants validates exactly as before — the stamping rules
    /// are a no-op, even for a tree that stamps ids nobody declared.
    #[test]
    fn gate_d_without_named_invariants_validates_exactly_as_before() {
        let ticket = stamped_ticket(&["INV-7"]);
        let index = GateDReadOutcome::Found(gate_d_index_for(&ticket, &conforming_manifest()));
        let members = gate_d_members(&ticket, &conforming_manifest());
        assert_eq!(
            validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None),
            Vec::<String>::new()
        );
        let unstamped =
            GateDReadOutcome::Found(gate_d_index_for(CONFORMING_TICKET, &conforming_manifest()));
        let unstamped_members = gate_d_members(CONFORMING_TICKET, &conforming_manifest());
        assert_eq!(
            validate_gate_d(&unstamped, &unstamped_members, "MAMBO-785", 40.0, &[], None),
            Vec::<String>::new()
        );
    }

    /// MAMBO-3-66: the opt-in signal is the PRD's declaration itself, and
    /// a PRD that declares the section but no well-formed entry neither
    /// covers nor permits unknown stamps.
    #[test]
    fn declared_invariant_ids_distinguishes_the_recorded_skip() {
        let without = "# PRD\n\n- P0: the widget must exist.\n";
        assert_eq!(declared_invariant_ids(without), None);
        let with = "# PRD\n\n- P0: the widget must exist.\n\n\
                    Named invariants:\n\
                    - INV-1: The widget never vanishes. (from: P0: the widget must exist.)\n";
        assert_eq!(declared_invariant_ids(with), Some(vec!["INV-1".to_owned()]));
        let empty_block = "# PRD\n\n- P0: the widget must exist.\n\nNamed invariants:\n\nprose\n";
        assert_eq!(declared_invariant_ids(empty_block), Some(Vec::new()));
        let tickets = BTreeMap::from([(TICKET_PATH.to_owned(), stamped_ticket(&["INV-1"]))]);
        let findings = invariant_stamp_findings(Some(&[]), &tickets);
        assert!(
            findings.iter().any(|finding| finding.contains("INV001")),
            "{findings:?}"
        );
    }

    // ---- independent Gate-D validator ----

    const TICKET_PATH: &str = "tickets/MAMBO-785-01.md";

    /// Builds a tree index whose declared digests are the real CAS
    /// digests of the supplied member content, so `gate_d_members(ticket,
    /// manifest)` built from the same strings binds cleanly against it.
    fn gate_d_index_for(ticket: &str, manifest: &str) -> Vec<u8> {
        serde_json::to_vec(&DecompositionTreeIndex {
            schema_version: DECOMPOSITION_TREE_SCHEMA_VERSION.to_owned(),
            files: BTreeMap::from([
                (
                    TICKET_PATH.to_owned(),
                    artifact_store::digest(ticket.as_bytes()),
                ),
                (
                    DAG_MANIFEST_PATH.to_owned(),
                    artifact_store::digest(manifest.as_bytes()),
                ),
            ]),
        })
        .expect("tree index encodes")
    }

    fn gate_d_members(ticket: &str, manifest: &str) -> BTreeMap<String, GateDReadOutcome> {
        BTreeMap::from([
            (
                TICKET_PATH.to_owned(),
                GateDReadOutcome::Found(ticket.as_bytes().to_vec()),
            ),
            (
                DAG_MANIFEST_PATH.to_owned(),
                GateDReadOutcome::Found(manifest.as_bytes().to_vec()),
            ),
        ])
    }

    /// AC: a valid fixture tree passes independent Gate D. This test never
    /// calls `lint_decomposition_output`, proving `validate_gate_d`'s
    /// independence from the decomposition stage's own self-lint.
    #[test]
    fn gate_d_accepts_conforming_tree_independent_of_self_lint() {
        let index =
            GateDReadOutcome::Found(gate_d_index_for(CONFORMING_TICKET, &conforming_manifest()));
        let members = gate_d_members(CONFORMING_TICKET, &conforming_manifest());
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        assert_eq!(findings, Vec::<String>::new());
    }

    #[test]
    fn gate_d_rejects_ticket_lint_violation() {
        let ticket = CONFORMING_TICKET.replace("- [ ] One criterion.", "No checkbox here.");
        let index = GateDReadOutcome::Found(gate_d_index_for(&ticket, &conforming_manifest()));
        let members = gate_d_members(&ticket, &conforming_manifest());
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        assert!(
            findings
                .iter()
                .any(|f| f.starts_with(TICKET_PATH) && f.contains("TKT")),
            "{findings:?}"
        );
    }

    #[test]
    fn gate_d_rejects_cyclic_dag() {
        // A genuine two-ticket cycle: two tickets depending on each other.
        let manifest = serde_json::json!({
            "schema_version": "program-dag.v0",
            "ticket_namespace": "MAMBO-785",
            "tickets": [
                {"id": "MAMBO-785-01", "path": TICKET_PATH, "title": "Build the widget", "risk_tier": "T1", "budget_usd": 2.0},
                {"id": "MAMBO-785-02", "path": "tickets/MAMBO-785-02.md", "title": "Build the gadget", "risk_tier": "T1", "budget_usd": 2.0}
            ],
            "edges": [
                {"from": "MAMBO-785-01", "to": "MAMBO-785-02"},
                {"from": "MAMBO-785-02", "to": "MAMBO-785-01"}
            ],
            "p0_coverage": {}
        })
        .to_string();
        let gadget_ticket = CONFORMING_TICKET
            .replace("MAMBO-785-01", "MAMBO-785-02")
            .replace("Build the widget", "Build the gadget");
        let index = GateDReadOutcome::Found(
            serde_json::to_vec(&DecompositionTreeIndex {
                schema_version: DECOMPOSITION_TREE_SCHEMA_VERSION.to_owned(),
                files: BTreeMap::from([
                    (
                        TICKET_PATH.to_owned(),
                        artifact_store::digest(CONFORMING_TICKET.as_bytes()),
                    ),
                    (
                        "tickets/MAMBO-785-02.md".to_owned(),
                        artifact_store::digest(gadget_ticket.as_bytes()),
                    ),
                    (
                        DAG_MANIFEST_PATH.to_owned(),
                        artifact_store::digest(manifest.as_bytes()),
                    ),
                ]),
            })
            .unwrap(),
        );
        let members = BTreeMap::from([
            (
                TICKET_PATH.to_owned(),
                GateDReadOutcome::Found(CONFORMING_TICKET.as_bytes().to_vec()),
            ),
            (
                "tickets/MAMBO-785-02.md".to_owned(),
                GateDReadOutcome::Found(gadget_ticket.as_bytes().to_vec()),
            ),
            (
                DAG_MANIFEST_PATH.to_owned(),
                GateDReadOutcome::Found(manifest.into_bytes()),
            ),
        ]);
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        assert!(
            findings.iter().any(|f| f.contains("DAG004")),
            "{findings:?}"
        );
    }

    #[test]
    fn gate_d_rejects_dangling_edge() {
        let manifest = conforming_manifest()
            .replace(r#""to":"MAMBO-785-01""#, r#""to":"MAMBO-785-09""#)
            .replace(
                r#""edges":[]"#,
                r#""edges":[{"from":"MAMBO-785-01","to":"MAMBO-785-09"}]"#,
            );
        let index = GateDReadOutcome::Found(gate_d_index_for(CONFORMING_TICKET, &manifest));
        let members = gate_d_members(CONFORMING_TICKET, &manifest);
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        assert!(
            findings.iter().any(|f| f.contains("DAG003")),
            "{findings:?}"
        );
    }

    #[test]
    fn gate_d_rejects_over_envelope_allocation() {
        let manifest =
            conforming_manifest().replace(r#""budget_usd":2.0"#, r#""budget_usd":100.0"#);
        let index = GateDReadOutcome::Found(gate_d_index_for(CONFORMING_TICKET, &manifest));
        let members = gate_d_members(CONFORMING_TICKET, &manifest);
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        assert!(
            findings.iter().any(|f| f.contains("DAG005")),
            "{findings:?}"
        );
    }

    #[test]
    fn gate_d_rejects_uncovered_p0_requirement() {
        let index =
            GateDReadOutcome::Found(gate_d_index_for(CONFORMING_TICKET, &conforming_manifest()));
        let members = gate_d_members(CONFORMING_TICKET, &conforming_manifest());
        let p0 = ["- P0: the widget must exist.".to_owned()];
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &p0, None);
        assert!(
            findings.iter().any(|f| f.contains("DAG006")),
            "{findings:?}"
        );
    }

    /// AC: mutation of an indexed member after index creation (a digest
    /// mismatch the live `ArtifactStore` reports on read) produces a
    /// Gate-D corruption finding, distinguishable from a missing member
    /// and from a store-native unreadable failure (its reason retained).
    #[test]
    fn gate_d_distinguishes_missing_corrupt_and_unreadable_members() {
        let index =
            GateDReadOutcome::Found(gate_d_index_for(CONFORMING_TICKET, &conforming_manifest()));
        let members = BTreeMap::from([
            (TICKET_PATH.to_owned(), GateDReadOutcome::Corrupt),
            (DAG_MANIFEST_PATH.to_owned(), GateDReadOutcome::Missing),
        ]);
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        assert!(
            findings
                .iter()
                .any(|f| f.contains(TICKET_PATH) && f.contains("corruption")),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|f| f.contains(DAG_MANIFEST_PATH) && f.contains("missing")),
            "{findings:?}"
        );

        let unreadable = BTreeMap::from([
            (
                TICKET_PATH.to_owned(),
                GateDReadOutcome::Unreadable("connection reset".to_owned()),
            ),
            (
                DAG_MANIFEST_PATH.to_owned(),
                GateDReadOutcome::Found(conforming_manifest().into_bytes()),
            ),
        ]);
        let findings = validate_gate_d(&index, &unreadable, "MAMBO-785", 40.0, &[], None);
        assert!(
            findings
                .iter()
                .any(|f| f.contains(TICKET_PATH) && f.contains("connection reset")),
            "{findings:?}"
        );
    }

    #[test]
    fn gate_d_findings_are_sorted_and_deduplicated() {
        // Two identical violations (duplicate manifest references) must
        // collapse to one canonical, sorted entry.
        let ticket = CONFORMING_TICKET.replace("- [ ] One criterion.", "No checkbox here.");
        let index = GateDReadOutcome::Found(gate_d_index_for(&ticket, &conforming_manifest()));
        let members = gate_d_members(&ticket, &conforming_manifest());
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        let mut sorted = findings.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(findings, sorted, "findings must already be canonical");
    }

    /// AC: mutation of an indexed member after index creation produces a
    /// digest-corruption finding derived by `validate_gate_d` itself, not
    /// merely by an externally supplied `GateDReadOutcome::Corrupt` tag.
    /// This proves the independent digest-binding comparison runs even
    /// when the loader (or a test fixture) hands the validator a `Found`
    /// outcome for tampered bytes.
    #[test]
    fn gate_d_detects_member_mutated_after_index_creation() {
        let index =
            GateDReadOutcome::Found(gate_d_index_for(CONFORMING_TICKET, &conforming_manifest()));
        let mutated_ticket = CONFORMING_TICKET.replace("widget", "tampered-widget");
        assert_ne!(
            mutated_ticket, CONFORMING_TICKET,
            "fixture must actually mutate content"
        );
        let members = gate_d_members(&mutated_ticket, &conforming_manifest());
        let findings = validate_gate_d(&index, &members, "MAMBO-785", 40.0, &[], None);
        assert!(
            findings
                .iter()
                .any(|f| f.contains(TICKET_PATH) && f.contains("digest")),
            "{findings:?}"
        );
    }

    // ---- machine retry/escalation topology ----

    /// AC: a fully encoded initial Gate-D failure causes a Tickets retry,
    /// and a subsequent fully encoded failure escalates at
    /// `gate-d-machine`.
    #[test]
    fn machine_escalates_gate_d_machine_after_a_second_failure() {
        let mut machine = machine(0.0);
        for value in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
        ] {
            machine.stage_request();
            machine.apply_response(completed(value)).expect("applies");
        }
        let violations = vec!["GATE-D: tickets/MAMBO-785-01.md:1:1 TKT001 bad title".to_owned()];
        machine.stage_request().expect("first tickets request");
        machine
            .apply_response(completed(gate_d_failed_tickets_result(violations.clone())))
            .expect("first gate-d failure is recorded and retried");
        assert_eq!(
            machine.next_stage(),
            Some(StageName::Tickets),
            "the one authorized retry re-requests tickets"
        );
        machine.stage_request().expect("retry tickets request");
        machine
            .apply_response(completed(gate_d_failed_tickets_result(violations)))
            .expect("second gate-d failure escalates rather than erroring");
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().expect("escalation");
        assert_eq!(escalation.gate, GATE_D_MACHINE_GATE);
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    /// AC: a Gate-D failure followed by a passing retry reaches `Pending`,
    /// clears the stale `gate-d-violations.v1` key, and validates the
    /// successful-retry terminal topology.
    #[test]
    fn machine_passing_retry_reaches_pending_and_clears_stale_violations() {
        let mut machine = machine(0.0);
        for value in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
        ] {
            machine.stage_request();
            machine.apply_response(completed(value)).expect("applies");
        }
        machine.stage_request().expect("first tickets request");
        let violations = vec!["GATE-D: tickets/MAMBO-785-01.md:1:1 TKT001 bad title".to_owned()];
        let expected_violations_ref =
            artifact_store::digest(&serde_json::to_vec(&violations).expect("violations serialize"));
        machine
            .apply_response(completed(gate_d_failed_tickets_result(violations)))
            .expect("applies");
        let retry_request = machine.stage_request().expect("retry tickets request");
        assert_eq!(
            retry_request.artifacts.get(GATE_D_VIOLATIONS_ARTIFACT),
            Some(&expected_violations_ref),
            "the retry request carries the persisted violation reference forward"
        );
        machine
            .apply_response(completed(tickets_result(None)))
            .expect("the passing retry applies");
        assert!(machine.next_stage().is_none());
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
        let tickets_stages: Vec<_> = envelope
            .stages
            .iter()
            .filter(|s| s.name == StageName::Tickets)
            .collect();
        assert_eq!(tickets_stages.len(), 2);
        validate_terminal_decomposition_envelope(&envelope).expect("declared validation");
    }

    #[test]
    fn gate_d_retry_replays_recorded_responses_without_changing_the_outcome() {
        let violations = vec!["GATE-D: missing ticket".to_owned()];
        let recorded = [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
            gate_d_failed_tickets_result(violations),
        ];
        let mut original = machine(0.0);
        let mut replayed = machine(0.0);
        for result in recorded {
            let original_request = original.stage_request().expect("stage requested");
            let replayed_request = replayed.stage_request().expect("stage replayed");
            assert_eq!(original_request.name, replayed_request.name);
            original.apply_response(completed(result.clone())).unwrap();
            replayed.apply_response(completed(result)).unwrap();
        }
        let original_retry = original.stage_request().expect("retry requested");
        let replayed_retry = replayed.stage_request().expect("retry replayed");
        assert_eq!(original_retry.name, StageName::Tickets);
        assert_eq!(original_retry.artifacts, replayed_retry.artifacts);
        let passing = tickets_result(None);
        original.apply_response(completed(passing.clone())).unwrap();
        replayed.apply_response(completed(passing)).unwrap();
        assert_eq!(
            original.finish().unwrap().outcome.status,
            replayed.finish().unwrap().outcome.status
        );
    }

    #[test]
    fn legacy_and_standard_decomposition_completions_are_separate() {
        let mut request = machine(0.0).stage_request().expect("stage request");
        request.name = StageName::Architect;
        let (standard_key, _) = crate::decomposition_completion_identity(&request);
        let mut old_json = serde_json::to_value(&request).unwrap();
        old_json.as_object_mut().unwrap().remove("mode");
        let legacy: super::DecompositionStageExecutionRequest =
            serde_json::from_value(old_json).unwrap();
        assert_eq!(legacy.mode, super::DecompositionMode::Legacy);
        let (legacy_key, _) = crate::decomposition_completion_identity(&legacy);
        assert_eq!(legacy_key.stage_name, "decomposition:architect");
        assert_eq!(standard_key.stage_name, "decomposition-standard:architect");
        assert_ne!(standard_key, legacy_key);
    }

    #[tokio::test]
    async fn an_unrecorded_legacy_architecture_cannot_be_executed_without_its_old_gate() {
        let mut request = machine(0.0).stage_request().expect("stage request");
        request.name = StageName::Architect;
        request.mode = super::DecompositionMode::Legacy;
        let request_id =
            evidence::telemetry::RequestId::from_bytes(*request.program.id.as_bytes()).unwrap();
        let request_ref = evidence::telemetry::RequestReference::new(request_id, None);
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://unused:unused@localhost/unused")
            .unwrap();
        let store = artifact_store::ArtifactStore::new(pool);
        let error = super::execute_decomposition_stage(
            request,
            &mut crate::NoCallGateway,
            None,
            None,
            &request_ref,
            &store,
        )
        .await
        .expect_err("legacy execution must not bypass the historical gate");
        assert!(
            error
                .to_string()
                .contains("replayed from recorded completions")
        );
    }

    /// AC: an untransformed successful Tickets result — one carrying a
    /// stale `gate-d-violations.v1` artifact-map key behind empty defects,
    /// the shape a bypassed transformer would leave behind — is rejected
    /// by strict machine decoding and cannot reach `Pending`.
    #[test]
    fn machine_rejects_untransformed_successful_tickets_response() {
        let mut machine = machine(0.0);
        for value in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
        ] {
            machine.stage_request();
            machine.apply_response(completed(value)).expect("applies");
        }
        let mut bypassed = tickets_result(None);
        bypassed
            .artifacts
            .insert(GATE_D_VIOLATIONS_ARTIFACT.to_owned(), digest(0x07));
        machine.stage_request();
        let error = machine
            .apply_response(completed(bypassed))
            .expect_err("a stale violations key behind empty defects must be refused");
        assert!(error.to_string().contains("gate-d"));
    }

    /// Regression (round-2 review finding noncanonical-gate-d-failure-accepted):
    /// `decode_gate_d_outcome` verifies the defects-JSON digest but must
    /// also reject a digest-consistent violation array that is not itself
    /// sorted and deduplicated. A noncanonical-but-digest-matching array
    /// must never drive a retry or an escalation.
    #[test]
    fn machine_rejects_noncanonical_gate_d_defects() {
        let mut machine = machine(0.0);
        for value in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
        ] {
            machine.stage_request();
            machine.apply_response(completed(value)).expect("applies");
        }
        // Noncanonical: unsorted and containing a duplicate — but the
        // persisted `gate-d-violations.v1` digest still matches this exact
        // (noncanonical) byte sequence, so digest equality alone would
        // accept it.
        let noncanonical = vec![
            "GATE-D: tickets/MAMBO-785-02.md:1:1 TKT001 bad title".to_owned(),
            "GATE-D: tickets/MAMBO-785-01.md:1:1 TKT001 bad title".to_owned(),
            "GATE-D: tickets/MAMBO-785-01.md:1:1 TKT001 bad title".to_owned(),
        ];
        machine.stage_request();
        let error = machine
            .apply_response(completed(gate_d_failed_tickets_result(noncanonical)))
            .expect_err("a noncanonical (unsorted/duplicated) defects array must be refused");
        assert!(
            error.to_string().contains("canonical"),
            "error must cite the canonicalization defect: {error}"
        );
    }

    /// AC: terminal-envelope validation rejects Pending and escalation
    /// histories that carry an unretried Gate-D failure.
    #[test]
    fn terminal_validator_rejects_unretried_gate_d_failure() {
        let mut machine = machine(0.0);
        for value in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
        ] {
            machine.stage_request();
            machine.apply_response(completed(value)).expect("applies");
        }
        machine.stage_request();
        machine
            .apply_response(completed(gate_d_failed_tickets_result(vec![
                "GATE-D: tickets/MAMBO-785-01.md:1:1 TKT001 bad title".to_owned(),
            ])))
            .expect("the first failure is recorded, awaiting its retry");
        assert_eq!(
            machine.next_stage(),
            Some(StageName::Tickets),
            "the run is not terminal while the retry is outstanding"
        );

        // A single, unretried Gate-D failure must never be the run's
        // terminal tickets record, whatever outcome status a bypass
        // might label it with: build both mislabelled envelopes directly
        // from a known-good terminal envelope and assert the independent
        // validator refuses each.
        let passing = passing_envelope();
        let mut pending_bypass = passing.clone();
        let failed_stage = gate_d_failed_record();
        *pending_bypass.stages.last_mut().expect("tickets stage") = failed_stage.clone();
        assert!(
            validate_terminal_decomposition_envelope(&pending_bypass).is_err(),
            "Pending must be rejected behind an unretried gate-d failure"
        );

        let mut escalated_bypass = pending_bypass;
        escalated_bypass.outcome = contracts::EvidenceOutcome {
            status: OutcomeStatus::Escalated,
            acceptance_basis: None,
            measures: None,
            escalation: Some(contracts::EscalationRecord {
                gate: GATE_D_MACHINE_GATE.to_owned(),
                iterations: 1,
                defects: vec!["GATE-D: a violation".to_owned()],
            }),
        };
        assert!(
            validate_terminal_decomposition_envelope(&escalated_bypass).is_err(),
            "gate-d-machine escalation must be rejected behind an unretried gate-d failure"
        );
    }

    /// Builds a known-good Pending terminal envelope (critique GO, a
    /// single passing Gate-D tickets stage) for topology-mutation tests.
    fn passing_envelope() -> contracts::EvidenceEnvelope {
        let mut machine = machine(0.0);
        for value in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
            tickets_result(None),
        ] {
            machine.stage_request();
            machine.apply_response(completed(value)).expect("applies");
        }
        machine.finish().expect("terminal envelope")
    }

    /// A Gate-D-failed tickets `StageRecord` in the exact shape
    /// `transform_tickets_response` encodes.
    fn gate_d_failed_record() -> StageRecord {
        let mut failed = record(
            StageName::Tickets,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            Some(vec!["GATE-D: a violation".to_owned()]),
        );
        failed.artifacts = Some(vec![digest(0x06), digest(0x07)]);
        failed
    }

    /// A self-lint-exhausted tickets `StageRecord`: empty recorded
    /// artifacts (`execute_tickets_stage`'s exhaustion branch emits
    /// nothing refusable), carrying no Gate-D state at all.
    fn self_lint_exhausted_record() -> StageRecord {
        let mut exhausted = record(
            StageName::Tickets,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            Some(vec![
                "tickets/MAMBO-785-01.md:1:1 TKT001 bad title".to_owned(),
            ]),
        );
        exhausted.artifacts = Some(Vec::new());
        exhausted
    }

    /// MAMBO-3-65 AC3: `validate_gate_d_topology` must not silently drop
    /// artifact-empty (self-lint-exhausted) tickets records before
    /// validating count and adjacency. Outside the two authorized
    /// mixed-retry rows of §2.1 (a no-Gate-D record *following* a Gate-D
    /// failure), a record carrying no Gate-D state must still be the
    /// run's *only* tickets record: never one extra record alongside
    /// other self-lint records, and never ahead of a Gate-D record.
    #[test]
    fn terminal_validator_rejects_extra_and_mixed_tickets_histories() {
        let passing = passing_envelope();

        // Two self-lint-exhausted tickets records (no Gate-D state at
        // all) must not be silently filtered down to an empty, trivially
        // valid Gate-D history.
        let mut extra_self_lint = passing.clone();
        *extra_self_lint.stages.last_mut().expect("tickets stage") = self_lint_exhausted_record();
        extra_self_lint.stages.push(self_lint_exhausted_record());
        assert!(
            validate_terminal_decomposition_envelope(&extra_self_lint).is_err(),
            "two self-lint-exhausted tickets records must be refused"
        );

        // A self-lint-exhausted record mixed with a real Gate-D-passing
        // tickets record must not be filtered down to a trivially valid
        // single-passing-record history.
        let mut mixed = passing.clone();
        let passing_tail = mixed.stages.pop().expect("tickets stage");
        mixed.stages.push(self_lint_exhausted_record());
        mixed.stages.push(passing_tail);
        assert!(
            validate_terminal_decomposition_envelope(&mixed).is_err(),
            "a mixed self-lint/gate-d tickets history must be refused"
        );
    }

    /// Drives the machine through critique GO and one fully encoded
    /// Gate-D failure, leaving the one authorized tickets retry
    /// outstanding — the shared prefix of both MAMBO-3-65 §2.1 rows.
    fn machine_awaiting_gate_d_retry() -> DecompositionMachine {
        let mut machine = machine(0.0);
        for value in [
            seed_result(),
            snapshot_result(),
            architect_result(),
            critique_result(StageVerdict::Go),
        ] {
            machine.stage_request();
            machine.apply_response(completed(value)).expect("applies");
        }
        machine.stage_request().expect("first tickets request");
        machine
            .apply_response(completed(gate_d_failed_tickets_result(vec![
                "GATE-D: tickets/MAMBO-785-01.md:1:1 TKT001 bad title".to_owned(),
            ])))
            .expect("the first gate-d failure is recorded and retried");
        assert_eq!(
            machine.next_stage(),
            Some(StageName::Tickets),
            "the one authorized retry re-requests tickets"
        );
        machine
    }

    fn tickets_count(envelope: &contracts::EvidenceEnvelope) -> usize {
        envelope
            .stages
            .iter()
            .filter(|stage| stage.name == StageName::Tickets)
            .count()
    }

    /// The terminal envelope of the `⟨fail, exhausted⟩` row: a Gate-D
    /// failure whose retry self-lint-exhausts.
    fn exhausted_retry_envelope() -> contracts::EvidenceEnvelope {
        let mut machine = machine_awaiting_gate_d_retry();
        machine.stage_request().expect("retry tickets request");
        machine
            .apply_response(completed(tickets_result(Some(SelfLintExhaustion {
                iterations: 3,
                defects: vec![
                    "tickets/MAMBO-785-01.md:1:1 TKT001 bad title. Remedy: fix".to_owned(),
                ],
            }))))
            .expect("the self-lint-exhausted retry applies");
        assert!(machine.next_stage().is_none());
        machine
            .finish()
            .expect("the mixed terminal is recorded, not refused")
    }

    /// MAMBO-3-65 AC1 (`⟨fail, exhausted⟩` row): a Gate-D failure whose
    /// retry self-lint-exhausts terminates `Escalated` at
    /// `decomposition-lint` with a durably recorded terminal envelope —
    /// `finish()` no longer refuses the terminal its own machine computed.
    #[test]
    fn gate_d_failure_then_exhausted_retry_records_its_escalation() {
        let envelope = exhausted_retry_envelope();
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().expect("escalation");
        assert_eq!(escalation.gate, DECOMPOSITION_LINT_GATE);
        assert_eq!(escalation.iterations, 3);
        assert_eq!(tickets_count(&envelope), 2, "both tickets records survive");
        validate_terminal_decomposition_envelope(&envelope)
            .expect("the independent validator accepts the exhausted-retry topology");
    }

    /// MAMBO-3-65 AC1 (`⟨fail, failed⟩` row): a Gate-D failure whose retry
    /// fails at the transport level terminates `Abandoned` with a durably
    /// recorded terminal envelope carrying the failure detail.
    #[test]
    fn gate_d_failure_then_failed_retry_records_its_abandonment() {
        let mut machine = machine_awaiting_gate_d_retry();
        machine.stage_request().expect("retry tickets request");
        // The shape `decomposition_failed_stage` records: a failing
        // verdict, the transport detail as the only defect, and no
        // recorded artifacts.
        let mut failed = record(
            StageName::Tickets,
            StageKind::Probabilistic,
            VerdictKind::ReportOnly,
            StageVerdict::Report,
            Some(vec!["provider unavailable".to_owned()]),
        );
        failed.artifacts = Some(Vec::new());
        machine
            .apply_response(DecompositionStageExecutionResponse::Failed(
                DecompositionFailedStage {
                    record: failed,
                    detail: "provider unavailable".to_owned(),
                },
            ))
            .expect("the failed retry applies");
        assert!(machine.next_stage().is_none());
        let envelope = machine
            .finish()
            .expect("the mixed terminal is recorded, not refused");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Abandoned);
        assert_eq!(
            envelope.outcome.measures.as_deref().expect("measures"),
            ["provider unavailable"]
        );
        assert_eq!(tickets_count(&envelope), 2, "both tickets records survive");
        validate_terminal_decomposition_envelope(&envelope)
            .expect("the independent validator accepts the failed-retry topology");
    }

    /// MAMBO-3-65 AC3 (fail-closed edge of the new rows): the two
    /// authorized mixed histories are accepted only behind the terminal
    /// the machine computes for them — a mixed retry relabelled `Pending`
    /// or escalated at `gate-d-machine` is still refused.
    #[test]
    fn terminal_validator_refuses_a_mixed_retry_with_a_foreign_terminal() {
        let accepted = exhausted_retry_envelope();

        let mut pending_bypass = accepted.clone();
        pending_bypass.outcome = contracts::EvidenceOutcome {
            status: OutcomeStatus::Pending,
            acceptance_basis: None,
            measures: None,
            escalation: None,
        };
        assert!(
            validate_terminal_decomposition_envelope(&pending_bypass).is_err(),
            "a mixed retry history must never park at awaiting-ratification"
        );

        let mut foreign_gate = accepted;
        foreign_gate.outcome.escalation = Some(contracts::EscalationRecord {
            gate: GATE_D_MACHINE_GATE.to_owned(),
            iterations: 2,
            defects: vec!["GATE-D: a violation".to_owned()],
        });
        assert!(
            validate_terminal_decomposition_envelope(&foreign_gate).is_err(),
            "a gate-d-machine escalation requires two real gate-d failures"
        );
    }

    #[test]
    fn instruction_carries_the_quantitative_limit_provenance_directive() {
        let instruction = decomposition_instruction(
            "MAMBO-785",
            40.0,
            &["- P0: must exist.".to_owned()],
            &[],
            None,
            None,
        );
        assert!(instruction.contains("QUANTITATIVE LIMIT PROVENANCE (TKT013)"));
        assert!(instruction.contains("(operator-stated: <source>)"));
        assert!(instruction.contains("(derived: <one-line derivation>)"));
    }

    #[test]
    fn unfixable_config_defect_triggers_fail_fast_only_on_missing_profile() {
        assert!(has_unfixable_config_defect(&[
            "tickets/MAMBO-785-01.md:10:1 TKT015 deliverable path \"vendor/service.cpp\" maps to no registered verification profile (ADR-0013: no profile, no admission)".to_owned(),
        ]));
        assert!(!has_unfixable_config_defect(&[
            "tickets/MAMBO-785-01.md:10:1 TKT015 deliverable path \"../escape.md\" is not a normalized repo-relative path".to_owned(),
            "tickets/MAMBO-785-01.md:12:1 TKT013 unsourced quantitative limit `3`".to_owned(),
        ]));

        // Verify a 1-iteration fail-fast escalation passes terminal validation.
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
                iterations: 1,
                defects: vec![
                    "tickets/MAMBO-785-01.md:10:1 TKT015 deliverable path \"vendor/service.cpp\" maps to no registered verification profile".to_owned(),
                ],
            }))))
            .expect("applies");
        let envelope = machine.finish().expect("terminal envelope");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        let escalation = envelope.outcome.escalation.as_ref().expect("escalation");
        assert_eq!(escalation.gate, DECOMPOSITION_LINT_GATE);
        assert_eq!(escalation.iterations, 1);
        validate_terminal_decomposition_envelope(&envelope).expect("validates");
    }

    /// Cross-stage contract satisfiability test: a compiled-epic PRD with
    /// zero-padded `INV-01`..`INV-12` (PRD005) and a product workspace under
    /// `products/<name>/` MUST have at least one valid ticket DAG that passes
    /// both `prd_lint` and `lint_decomposition_output` / `validate_gate_d`
    /// with zero violations.
    #[test]
    fn compiled_epic_prd_to_decomposition_lint_is_satisfiable() {
        let mut inv_lines = String::new();
        for n in 1..=12 {
            inv_lines.push_str(&format!(
                "- INV-{n:02}: Invariant {n} holds at runtime. (from: P0-01)\n"
            ));
        }
        let prd = format!(
            "## Executive Summary\n\nBuild the evaluation product.\n\n\
             ## Problem Statement\n\nNeed an evaluation harness.\n\n\
             ## User Personas\n\nOperator.\n\n\
             ## User Journeys\n\nRun evaluation.\n\n\
             ## Feature Requirements\n\n\
             - P0-01: Render evaluation dashboard under `products/video-call-evaluation-v4/`.\n\
               - [ ] Dashboard MUST render.\n\n\
             Named invariants:\n\
             {inv_lines}\n\
             Budget envelope: $40.00 USD\n"
        );
        assert_eq!(
            prd_lint::lint_prd(&prd, 40.0),
            Vec::new(),
            "compiled-epic PRD must pass prd_lint"
        );
        let declared = declared_invariant_ids(&prd).expect("named invariants present");
        assert_eq!(declared.len(), 12);
        assert_eq!(declared[0], "INV-01");
        assert_eq!(declared[11], "INV-12");

        let stamps: Vec<&str> = declared.iter().map(String::as_str).collect();
        let stamp_block = stamps
            .iter()
            .map(|id| format!("- {id}\n"))
            .collect::<String>();
        let ticket = CONFORMING_TICKET
            .replacen(
                "## 3. Acceptance criteria",
                &format!(
                    "Deliverable paths:\n\
                     - products/video-call-evaluation-v4/src/app/page.tsx\n\
                     - products/video-call-evaluation-v4/src/lib/scoring.ts\n\n\
                     Invariants:\n\
                     {stamp_block}\n\
                     ## 3. Acceptance criteria"
                ),
                1,
            )
            .replacen(
                "- [ ] Widget builds cleanly.",
                "- [ ] Retry limit is 3 attempts (operator-stated: epic P0-01).",
                1,
            );

        let manifest = conforming_manifest();
        let output = format!(
            "===FILE: {TICKET_PATH}===\n{ticket}===END FILE===\n\
             ===FILE: {DAG_MANIFEST_PATH}===\n{manifest}\n===END FILE===\n"
        );
        assert!(
            lint_decomposition_output(&output, "MAMBO-785", 40.0, &[], Some(&declared[..])).is_ok(),
            "products/ deliverable paths + zero-padded INV-01..INV-12 must pass self-lint"
        );

        let index = GateDReadOutcome::Found(gate_d_index_for(&ticket, &manifest));
        let members = gate_d_members(&ticket, &manifest);
        assert_eq!(
            validate_gate_d(
                &index,
                &members,
                "MAMBO-785",
                40.0,
                &[],
                Some(&declared[..]),
            ),
            Vec::<String>::new(),
            "Gate D must agree with self-lint"
        );

        // Exact-match guarantee: stamping `INV-1` instead of `INV-01` is still rejected.
        let unpadded = ticket.replacen("- INV-01\n", "- INV-1\n", 1);
        let unpadded_index = GateDReadOutcome::Found(gate_d_index_for(&unpadded, &manifest));
        let unpadded_members = gate_d_members(&unpadded, &manifest);
        let mismatches = validate_gate_d(
            &unpadded_index,
            &unpadded_members,
            "MAMBO-785",
            40.0,
            &[],
            Some(&declared[..]),
        );
        assert!(
            mismatches.iter().any(|m| m.contains("INV001"))
                && mismatches.iter().any(|m| m.contains("INV002")),
            "INV-1 must never silently match INV-01: {mismatches:?}"
        );
    }
}
