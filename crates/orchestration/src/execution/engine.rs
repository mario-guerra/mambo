//! The durable execution engine (SALSA-2-11, FR2–FR9): drives the pure
//! [`ExecutionMachine`] through ports so every effect crosses an explicit,
//! testable boundary.
//!
//! Crash-safety protocol (E-SALSA-2-11-05), per artifact-producing stage:
//! 1. `insert_dispatched` commits `(request_id, stage_name, attempt)` BEFORE
//!    the runner is invoked.
//! 2. The runner executes exactly once per dispatched row. On replay, an
//!    `AlreadyCompleted` row replays the stored outcome without
//!    redispatching; a `dispatched`-without-completion row is IN-DOUBT and
//!    escalates — the runner is never re-invoked for it.
//! 3. Completion (outputs, verdict, disposition) and every idempotency
//!    claim commit in ONE transaction. `CleanupFailed` is a COMPLETED
//!    disposition that escalates — never in-doubt.
//! 4. The terminal envelope is rebuilt from durable rows only (operation
//!    timestamps, attribution-derived invocations, CAS digests), so a
//!    replayed `append_idempotent` sees byte-identical bytes.
//!
//! Claim contract (ticket N3): each completed stage claims every output
//! under `request:{stage}:{artifact}:attempt:{n}` (attempt-qualified —
//! review/fix/test legitimately rerun with different bytes, and claims are
//! immutable), the transformed findings claim
//! `request:test:findings:attempt:{n}`, and the final result tree claims
//! the literal `request:result-tree:v1` atomically with the passing test
//! completion.

use std::collections::BTreeMap;

use contracts::{CheckResultValue, EvidenceConsumptionV2, RiskTier, StageVerdict};
use stage_runner::bar::CONTINUITY_LEDGER_ARTIFACT;
use stage_runner::execution::RESULT_TREE_ARTIFACT;
use uuid::Uuid;

use super::{
    ExecutionRequest,
    admission::Admission,
    machine::{
        CompletedStageRecord, Directive, EnvelopeIdentity, ExecStage, ExecutionMachine, LoopLimits,
        MachineError, MachineEvent, NamedDigest, RESULT_TREE_CLAIM_KEY, StageDispatch,
        TerminalOutcome, build_terminal_envelope, verify_check,
    },
    persistence::{
        CompletedOperation, CompletionDisposition, DispatchState, ExecutionStateError,
        OperationOutput, PendingClaim,
    },
    transformer::{transform_failed_test_report, transform_failed_verify_report},
};

/// A successful stage run as the driver reports it. Everything evidential
/// (timestamps, invocations) is re-derived from durable sources instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverStageOutcome {
    pub verdict: StageVerdict,
    pub artifacts: Vec<NamedDigest>,
    /// True when primary work completed and persisted but cleanup failed
    /// (`ExecutionError::CleanupFailed`): completed + escalate, never
    /// in-doubt.
    pub cleanup_failed: bool,
    /// MAMBO-V2-08: the runner's flat prefixed envelope measures
    /// (`ExecutionReport.measures`), destined for `outcome.measures` only
    /// — stage records stay closed. Appended verbatim; the engine makes
    /// them durable under the stage's measures claim so replays rebuild
    /// identical envelope bytes.
    pub measures: Vec<String>,
}

/// Replay-stable accounting for a stage: the model invocations attributed
/// to `(request_id, stage_id)` and the performing model id. Deterministic
/// stages return an empty set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StageAccounting {
    pub performer: Option<String>,
    pub invocations: Vec<contracts::ModelInvocation>,
}

/// A stage-run failure (validation, tooling, budget, …): terminal for the
/// request. The operation row stays `dispatched`, which a replay reports
/// as in-doubt — the same escalated terminal, never a second run.
#[derive(Debug)]
pub struct DriverFailure {
    pub taxonomy: String,
    pub detail: String,
}

/// Everything the test stage's QA-bar assessment consumes from machine
/// state (MAMBO-V2-08, spec §5.3): the session's verify receipts (so the
/// `patch=<digest>` conjunct can match the candidate tree), the current QA
/// round, the prior per-clause outcomes over identical inputs (divergence
/// duty), and the publication branch (continuity ledger). Neutral engine
/// types — the wiring converts them to the runner's bar context.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TestBarInputs {
    /// The monotonically increasing test (QA) round, 1-based.
    pub test_attempt: u32,
    /// The session's verify receipts exactly as the terminal envelope
    /// records them in `checks.deterministic` (`verify:attempt:<N>` with
    /// detail `verify-report.v1=<digest>,patch=<digest>`).
    pub verify_checks: Vec<VerifyReceipt>,
    /// Clause id → outcome value from the latest prior test round over
    /// IDENTICAL inputs (read from its durable continuity ledger). Empty
    /// when no identical prior round exists — then the determinism duty
    /// has nothing to compare against.
    pub prior_clause_outcomes: BTreeMap<String, String>,
    /// The session's publication branch, recorded in the continuity
    /// ledger. `None` only when genuinely absent.
    pub publication_branch: Option<String>,
}

/// One verify receipt as machine state records it: the deterministic
/// check's name, pass/fail result, and verbatim detail string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReceipt {
    pub name: String,
    pub passed: bool,
    pub detail: Option<String>,
}

/// Runs one execution stage through the merged runner (or a scripted fake).
#[allow(async_fn_in_trait)]
pub trait StageDriver {
    /// Executes the dispatched stage exactly once under `stage_id`.
    async fn run_stage(
        &mut self,
        dispatch: &StageDispatch,
        stage_id: Uuid,
    ) -> Result<DriverStageOutcome, DriverFailure>;

    /// MAMBO-V2-08: hands the driver the machine-derived QA-bar inputs for
    /// the IMMEDIATELY FOLLOWING test-stage `run_stage` call. The engine
    /// calls this before every test dispatch it actually runs; drivers
    /// that ignore it (scripted fakes) keep compiling unchanged, and the
    /// production driver falls back to the fail-closed default bar context
    /// when no inputs were provided.
    fn prepare_test_bar(&mut self, _inputs: TestBarInputs) {}

    /// Replay-stable accounting for a completed stage (attribution rows
    /// keyed by `stage_id` in production).
    async fn stage_accounting(
        &mut self,
        stage: ExecStage,
        stage_id: Uuid,
    ) -> Result<StageAccounting, DriverFailure>;
}

/// Durable operation state and claims (production: `ExecutionStateRepo`).
#[allow(async_fn_in_trait)]
pub trait StatePort {
    async fn insert_dispatched(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
        stage_id: Uuid,
        input_digests: &[String],
    ) -> Result<DispatchState, ExecutionStateError>;

    #[allow(clippy::too_many_arguments)]
    async fn complete_operation(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
        verdict: &str,
        disposition: CompletionDisposition,
        outputs: &[OperationOutput],
        claims: &[PendingClaim],
    ) -> Result<(), ExecutionStateError>;

    async fn completed_operation(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
    ) -> Result<Option<CompletedOperation>, ExecutionStateError>;

    async fn claim(
        &self,
        request_id: Uuid,
        key: &str,
        digest: &str,
    ) -> Result<(), ExecutionStateError>;

    /// Reads the digest bound to a request-scoped claim key, when claimed
    /// (MAMBO-V2-08: replays recover the runner's envelope measures from
    /// the stage's measures claim).
    async fn claimed_digest(
        &self,
        request_id: Uuid,
        key: &str,
    ) -> Result<Option<String>, ExecutionStateError>;
}

/// Content-addressed bytes (production: `ArtifactStore`).
#[allow(async_fn_in_trait)]
pub trait BlobPort {
    async fn get(&self, digest: &str) -> Result<Option<Vec<u8>>, String>;
    async fn put(&self, bytes: &[u8], media_type: &str) -> Result<String, String>;
}

/// Terminal evidence append (production: `EvidenceStore::append_idempotent`
/// after `evidence::validate_declared`).
#[allow(async_fn_in_trait)]
pub trait EvidencePort {
    async fn append_idempotent(
        &self,
        request_id: Uuid,
        envelope: &[u8],
    ) -> Result<(i64, String), String>;

    /// Latest-record-keyed idempotent append (SALSA-3-39): the resumed
    /// terminal is the chain's SECOND execute terminal, which
    /// `append_idempotent` (first-record-keyed) would refuse. Identical
    /// bytes already latest replay as a no-op.
    async fn append_latest_idempotent(
        &self,
        request_id: Uuid,
        envelope: &[u8],
    ) -> Result<(i64, String), String>;

    /// Appends a narration record unless an identical record already
    /// exists anywhere in the request's chain (SALSA-3-39): a replay after
    /// the resumed terminal landed must not append the narration twice.
    async fn append_narration_once(&self, request_id: Uuid, envelope: &[u8]) -> Result<(), String>;
}

/// Engine configuration resolved by the workflow wiring from trusted
/// runtime configuration (never from request payloads).
#[derive(Debug, Clone, PartialEq)]
pub struct EngineConfig {
    pub limits: LoopLimits,
    pub workflow_version: String,
    pub policy_version: String,
    pub budget_usd: f64,
    /// SALSA-3-32: the configured harness per probabilistic stage as
    /// free-form outcome measures (`harness.<stage>=<harness_id>`),
    /// resolved by the wiring from the harness registry. Recorded in the
    /// terminal envelope without any schema change.
    pub harness_measures: Vec<String>,
}

/// The appended terminal evidence.
#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionTerminal {
    pub outcome: TerminalOutcome,
    pub envelope: Vec<u8>,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}

/// Engine failures that cannot produce a terminal envelope (infrastructure
/// refusals and protocol bugs). Gate failures (exhaustion, in-doubt,
/// cleanup-failed, stage failure) are NOT errors — they terminate with an
/// escalated envelope.
#[derive(Debug)]
pub enum EngineError {
    State(ExecutionStateError),
    Machine(MachineError),
    Blob(String),
    Evidence(String),
    Protocol(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::State(error) => write!(formatter, "execution state failure: {error}"),
            Self::Machine(error) => write!(formatter, "routing protocol violation: {error}"),
            Self::Blob(detail) => write!(formatter, "artifact access failure: {detail}"),
            Self::Evidence(detail) => write!(formatter, "evidence append failure: {detail}"),
            Self::Protocol(detail) => write!(formatter, "engine protocol violation: {detail}"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<ExecutionStateError> for EngineError {
    fn from(error: ExecutionStateError) -> Self {
        Self::State(error)
    }
}

impl From<MachineError> for EngineError {
    fn from(error: MachineError) -> Self {
        Self::Machine(error)
    }
}

pub(crate) fn parse_verdict(value: &str) -> Result<StageVerdict, EngineError> {
    match value {
        "pass" => Ok(StageVerdict::Pass),
        "fail" => Ok(StageVerdict::Fail),
        "go" => Ok(StageVerdict::Go),
        "hold" => Ok(StageVerdict::Hold),
        "report" => Ok(StageVerdict::Report),
        other => Err(EngineError::Protocol(format!(
            "stored verdict {other:?} is not a stage verdict"
        ))),
    }
}

pub(crate) fn completion_claims(
    dispatch: &StageDispatch,
    outcome: &DriverStageOutcome,
) -> Vec<PendingClaim> {
    let mut claims: Vec<PendingClaim> = outcome
        .artifacts
        .iter()
        .map(|artifact| PendingClaim {
            key: format!(
                "request:{}:{}:attempt:{}",
                dispatch.stage.as_str(),
                artifact.name,
                dispatch.attempt
            ),
            digest: artifact.digest.clone(),
        })
        .collect();
    if dispatch.stage == ExecStage::Test
        && outcome.verdict == StageVerdict::Pass
        && let Some(tree) = outcome
            .artifacts
            .iter()
            .find(|artifact| artifact.name == RESULT_TREE_ARTIFACT)
    {
        claims.push(PendingClaim {
            key: RESULT_TREE_CLAIM_KEY.to_owned(),
            digest: tree.digest.clone(),
        });
    }
    claims
}

/// The claim key binding one stage attempt's runner-emitted envelope
/// measures to their CAS document (MAMBO-V2-08). Attempt-qualified like
/// every artifact claim; no runner artifact is named `measures`, so the
/// key never collides with an output claim.
pub(crate) fn measures_claim_key(stage: &str, attempt: u32) -> String {
    format!("request:{stage}:measures:attempt:{attempt}")
}

/// Persists one stage attempt's runner measures as a CAS document and
/// returns the pending claim that binds them atomically with the stage
/// completion (MAMBO-V2-08). `None` when the stage emitted no measures —
/// then nothing needs recovering on replay.
pub(crate) async fn measures_claim<B: BlobPort>(
    dispatch: &StageDispatch,
    outcome: &DriverStageOutcome,
    blobs: &B,
) -> Result<Option<PendingClaim>, EngineError> {
    if outcome.measures.is_empty() {
        return Ok(None);
    }
    let bytes = serde_json::to_vec(&outcome.measures)
        .map_err(|error| EngineError::Protocol(format!("measures serialization: {error}")))?;
    let digest = blobs
        .put(&bytes, "application/json")
        .await
        .map_err(EngineError::Blob)?;
    Ok(Some(PendingClaim {
        key: measures_claim_key(dispatch.stage.as_str(), dispatch.attempt),
        digest,
    }))
}

/// Recovers one completed stage attempt's runner measures from its durable
/// measures claim (MAMBO-V2-08). The single read path for fresh runs and
/// replays alike, so both rebuild byte-identical terminal envelopes. Empty
/// when the stage claimed no measures.
pub(crate) async fn recorded_stage_measures<S, B>(
    request_id: Uuid,
    dispatch: &StageDispatch,
    state: &S,
    blobs: &B,
) -> Result<Vec<String>, EngineError>
where
    S: StatePort,
    B: BlobPort,
{
    let key = measures_claim_key(dispatch.stage.as_str(), dispatch.attempt);
    let Some(digest) = state.claimed_digest(request_id, &key).await? else {
        return Ok(Vec::new());
    };
    let bytes = blobs
        .get(&digest)
        .await
        .map_err(EngineError::Blob)?
        .ok_or_else(|| {
            EngineError::Blob(format!(
                "recorded stage measures {digest} are not in the CAS"
            ))
        })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        EngineError::Protocol(format!(
            "recorded stage measures {digest} do not deserialize: {error}"
        ))
    })
}

/// Derives the QA-bar inputs for one test dispatch from machine state
/// (MAMBO-V2-08): verify receipts exactly as the terminal envelope records
/// them (the same [`verify_check`] derivation), the dispatch's own attempt
/// as the QA round, the prior per-clause outcomes read from the durable
/// continuity ledger of the latest identical-input test round, and the
/// session's deterministic publication branch.
pub(crate) async fn test_bar_inputs<B: BlobPort>(
    request_id: Uuid,
    dispatch: &StageDispatch,
    records: &[CompletedStageRecord],
    blobs: &B,
) -> Result<TestBarInputs, EngineError> {
    let verify_checks = records
        .iter()
        .filter_map(verify_check)
        .map(|check| VerifyReceipt {
            name: check.name,
            passed: check.result == CheckResultValue::Pass,
            detail: check.detail,
        })
        .collect();
    Ok(TestBarInputs {
        test_attempt: dispatch.attempt,
        verify_checks,
        prior_clause_outcomes: prior_clause_outcomes(dispatch, records, blobs).await?,
        // Mirrors `gh::publish::publication_branch` (`mambo/<request-id>`);
        // the dependency direction is gh → execution state, so the grammar
        // is restated here exactly like the runner restates shared
        // constants.
        publication_branch: Some(format!("mambo/{request_id}")),
    })
}

/// The prior per-clause outcomes for the determinism duty (spec §5.3):
/// clause id → outcome value from the continuity ledger of the LATEST
/// prior test round whose named inputs are identical to this dispatch's.
/// Empty when no identical prior round exists or the prior round recorded
/// no ledger — then there is genuinely nothing to compare against. A
/// present-but-unreadable ledger fails closed as an engine error.
async fn prior_clause_outcomes<B: BlobPort>(
    dispatch: &StageDispatch,
    records: &[CompletedStageRecord],
    blobs: &B,
) -> Result<BTreeMap<String, String>, EngineError> {
    let mut inputs: Vec<(&str, &str)> = dispatch
        .inputs
        .iter()
        .map(|input| (input.name.as_str(), input.digest.as_str()))
        .collect();
    inputs.sort_unstable();
    let prior = records.iter().rev().find(|record| {
        record.stage == ExecStage::Test && {
            let mut prior_inputs: Vec<(&str, &str)> = record
                .inputs
                .iter()
                .map(|input| (input.name.as_str(), input.digest.as_str()))
                .collect();
            prior_inputs.sort_unstable();
            prior_inputs == inputs
        }
    });
    let Some(ledger) = prior.and_then(|record| {
        record
            .artifacts
            .iter()
            .find(|artifact| artifact.name == CONTINUITY_LEDGER_ARTIFACT)
    }) else {
        return Ok(BTreeMap::new());
    };
    let bytes = blobs
        .get(&ledger.digest)
        .await
        .map_err(EngineError::Blob)?
        .ok_or_else(|| {
            EngineError::Blob(format!(
                "continuity ledger {} is not in the CAS",
                ledger.digest
            ))
        })?;
    let document: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
        EngineError::Protocol(format!("continuity ledger {}: {error}", ledger.digest))
    })?;
    let clauses = document
        .get("clauses")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            EngineError::Protocol(format!(
                "continuity ledger {} records no clauses array",
                ledger.digest
            ))
        })?;
    let mut outcomes = BTreeMap::new();
    for clause in clauses {
        let id = clause.get("id").and_then(serde_json::Value::as_str);
        let outcome = clause.get("outcome").and_then(serde_json::Value::as_str);
        let (Some(id), Some(outcome)) = (id, outcome) else {
            return Err(EngineError::Protocol(format!(
                "continuity ledger {} records a clause without id/outcome",
                ledger.digest
            )));
        };
        outcomes.insert(id.to_owned(), outcome.to_owned());
    }
    Ok(outcomes)
}

/// Drives one admitted execution request to its single terminal envelope.
/// Deterministic given durable state: replays converge on identical bytes.
#[allow(clippy::too_many_arguments)]
pub async fn run_execution<D, S, B, E>(
    request: &ExecutionRequest,
    admission: &Admission,
    consumption: Option<EvidenceConsumptionV2>,
    config: &EngineConfig,
    driver: &mut D,
    state: &S,
    blobs: &B,
    evidence: &E,
) -> Result<ExecutionTerminal, EngineError>
where
    D: StageDriver,
    S: StatePort,
    B: BlobPort,
    E: EvidencePort,
{
    let (mut machine, directive) = ExecutionMachine::new(
        config.limits,
        &admission.ticket_digest,
        &admission.test_command_digest,
        &admission.verify_command_digest,
    );
    let mut records: Vec<CompletedStageRecord> = Vec::new();
    let terminal_outcome = drive_machine(
        request.request_id,
        &mut machine,
        directive,
        &mut records,
        driver,
        state,
        blobs,
    )
    .await?;

    let mut binding_measures = admission.binding_measures(request.ticket_index);
    binding_measures.extend(retry_lineage_measure(request));
    binding_measures.extend(request.retry_measures.iter().cloned());
    binding_measures.extend(config.harness_measures.iter().cloned());
    let identity = EnvelopeIdentity {
        request_id: request.request_id,
        planning_request_id: request.planning_request_id,
        workflow_version: config.workflow_version.clone(),
        policy_version: config.policy_version.clone(),
        target_refs: request.target_refs.clone(),
        risk_tier: admission.risk_tier,
        budget_usd: config.budget_usd,
        binding_measures,
        consumption,
    };
    let envelope = build_terminal_envelope(&identity, &records, &terminal_outcome);
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| EngineError::Protocol(format!("envelope serialization: {error}")))?;
    let (evidence_seq, evidence_hash) = evidence
        .append_idempotent(request.request_id, &bytes)
        .await
        .map_err(EngineError::Evidence)?;
    Ok(ExecutionTerminal {
        outcome: terminal_outcome,
        envelope: bytes,
        evidence_seq,
        evidence_hash,
    })
}

/// Drives the routing machine from `directive` to its terminal outcome
/// under the crash-safety protocol (E-05): dispatch row before the runner,
/// completion + claims in one transaction, every fact re-readable from
/// durable rows. Shared by the admitted run ([`run_execution`]) and the
/// fix-stage resume (gap #73) so both follow identical boundaries.
pub(crate) async fn drive_machine<D, S, B>(
    request_id: Uuid,
    machine: &mut ExecutionMachine,
    mut directive: Directive,
    records: &mut Vec<CompletedStageRecord>,
    driver: &mut D,
    state: &S,
    blobs: &B,
) -> Result<TerminalOutcome, EngineError>
where
    D: StageDriver,
    S: StatePort,
    B: BlobPort,
{
    loop {
        match directive {
            Directive::Dispatch(ref dispatch) => {
                let dispatch = dispatch.clone();
                let input_digests: Vec<String> = dispatch
                    .inputs
                    .iter()
                    .map(|input| input.digest.clone())
                    .collect();
                let minted = Uuid::now_v7();
                let dispatched = state
                    .insert_dispatched(
                        request_id,
                        dispatch.stage.as_str(),
                        dispatch.attempt as i32,
                        minted,
                        &input_digests,
                    )
                    .await?;
                let operation = match dispatched {
                    DispatchState::Dispatched { stage_id } => {
                        // MAMBO-V2-08: a test dispatch that actually runs
                        // receives the machine-derived QA-bar inputs first;
                        // replayed rows never re-run the driver and need
                        // none.
                        if dispatch.stage == ExecStage::Test {
                            let inputs =
                                test_bar_inputs(request_id, &dispatch, records, blobs).await?;
                            driver.prepare_test_bar(inputs);
                        }
                        match driver.run_stage(&dispatch, stage_id).await {
                            Ok(outcome) => {
                                let disposition = if outcome.cleanup_failed {
                                    CompletionDisposition::CleanupFailed
                                } else {
                                    CompletionDisposition::Completed
                                };
                                let outputs: Vec<OperationOutput> = outcome
                                    .artifacts
                                    .iter()
                                    .map(|artifact| OperationOutput {
                                        name: artifact.name.clone(),
                                        digest: artifact.digest.clone(),
                                    })
                                    .collect();
                                let mut claims = completion_claims(&dispatch, &outcome);
                                // MAMBO-V2-08: the runner's envelope
                                // measures become durable atomically with
                                // the completion, so replays rebuild the
                                // identical terminal envelope.
                                claims.extend(measures_claim(&dispatch, &outcome, blobs).await?);
                                state
                                    .complete_operation(
                                        request_id,
                                        dispatch.stage.as_str(),
                                        dispatch.attempt as i32,
                                        outcome.verdict.as_str(),
                                        disposition,
                                        &outputs,
                                        &claims,
                                    )
                                    .await?;
                                state
                                    .completed_operation(
                                        request_id,
                                        dispatch.stage.as_str(),
                                        dispatch.attempt as i32,
                                    )
                                    .await?
                                    .ok_or_else(|| {
                                        EngineError::Protocol(
                                            "completed operation not readable after completion"
                                                .to_owned(),
                                        )
                                    })?
                            }
                            Err(failure) => {
                                // The row stays dispatched: a replay sees
                                // in-doubt and escalates identically.
                                return Ok(TerminalOutcome::Escalated {
                                    gate: dispatch.stage.as_str().to_owned(),
                                    iterations: dispatch.attempt,
                                    defects: vec![format!(
                                        "stage-failure ({}): {}",
                                        failure.taxonomy, failure.detail
                                    )],
                                });
                            }
                        }
                    }
                    DispatchState::AlreadyCompleted(operation) => operation,
                    DispatchState::InDoubt { stage_id } => {
                        return Ok(TerminalOutcome::Escalated {
                            gate: dispatch.stage.as_str().to_owned(),
                            iterations: dispatch.attempt,
                            defects: vec![format!(
                                "in-doubt-operation: {} attempt {} (stage_id {stage_id}) was \
                                 dispatched but never completed; refusing to redispatch",
                                dispatch.stage.as_str(),
                                dispatch.attempt
                            )],
                        });
                    }
                };

                let accounting = driver
                    .stage_accounting(dispatch.stage, operation.stage_id)
                    .await
                    .map_err(|failure| {
                        EngineError::Protocol(format!(
                            "stage accounting failed: {}: {}",
                            failure.taxonomy, failure.detail
                        ))
                    })?;
                let verdict = parse_verdict(&operation.verdict)?;
                let artifacts: Vec<NamedDigest> = operation
                    .outputs
                    .iter()
                    .map(|output| NamedDigest::new(&output.name, &output.digest))
                    .collect();
                // MAMBO-V2-08: read the measures back through the durable
                // claim on fresh runs and replays alike — one code path,
                // byte-identical envelopes.
                let measures = recorded_stage_measures(request_id, &dispatch, state, blobs).await?;
                records.push(CompletedStageRecord {
                    stage: dispatch.stage,
                    stage_id: operation.stage_id,
                    attempt: dispatch.attempt,
                    verdict,
                    started_at: operation.dispatched_at,
                    ended_at: operation.completed_at,
                    inputs: dispatch.inputs.clone(),
                    artifacts: artifacts.clone(),
                    invocations: accounting.invocations,
                    performer: accounting.performer,
                    measures,
                });

                if operation.disposition == CompletionDisposition::CleanupFailed {
                    // Primary work is persisted and claimed; the request
                    // still terminates escalated (E-05).
                    return Ok(TerminalOutcome::Escalated {
                        gate: dispatch.stage.as_str().to_owned(),
                        iterations: dispatch.attempt,
                        defects: vec![format!(
                            "cleanup-failed: {} attempt {} completed its primary work but \
                             workspace cleanup failed; artifacts are persisted and claimed",
                            dispatch.stage.as_str(),
                            dispatch.attempt
                        )],
                    });
                }

                directive = machine.advance(MachineEvent::StageCompleted {
                    stage: dispatch.stage,
                    verdict,
                    artifacts,
                })?;
            }
            Directive::TransformFailure {
                ref test_report_digest,
                ref patch_digest,
            } => {
                let report_bytes = blobs
                    .get(test_report_digest)
                    .await
                    .map_err(EngineError::Blob)?
                    .ok_or_else(|| {
                        EngineError::Blob(format!(
                            "failed test report {test_report_digest} is not in the CAS"
                        ))
                    })?;
                let findings =
                    transform_failed_test_report(&report_bytes, test_report_digest, patch_digest)
                        .map_err(|error| {
                        EngineError::Protocol(format!(
                            "deterministic transformer refused the persisted report: {error}"
                        ))
                    })?;
                let digest = blobs
                    .put(&findings, "application/json")
                    .await
                    .map_err(EngineError::Blob)?;
                state
                    .claim(
                        request_id,
                        &format!("request:test:findings:attempt:{}", machine.test_fails()),
                        &digest,
                    )
                    .await?;
                directive = machine.advance(MachineEvent::FindingsReady { digest })?;
            }
            // MAMBO-3-49 AC2: the deterministic verify-FAIL bridge. Keyed
            // on the monotonic verify attempt (NOT the consecutive-FAIL
            // counter, which resets on PASS), so every verify round claims
            // a distinct findings key.
            Directive::TransformVerifyFailure {
                ref verify_report_digest,
                ref patch_digest,
                verify_attempt,
            } => {
                let report_bytes = blobs
                    .get(verify_report_digest)
                    .await
                    .map_err(EngineError::Blob)?
                    .ok_or_else(|| {
                        EngineError::Blob(format!(
                            "failed verify report {verify_report_digest} is not in the CAS"
                        ))
                    })?;
                let findings = transform_failed_verify_report(
                    &report_bytes,
                    verify_report_digest,
                    patch_digest,
                )
                .map_err(|error| {
                    EngineError::Protocol(format!(
                        "deterministic verify transformer refused the persisted report: {error}"
                    ))
                })?;
                let digest = blobs
                    .put(&findings, "application/json")
                    .await
                    .map_err(EngineError::Blob)?;
                state
                    .claim(
                        request_id,
                        &format!("request:verify:findings:attempt:{verify_attempt}"),
                        &digest,
                    )
                    .await?;
                directive = machine.advance(MachineEvent::FindingsReady { digest })?;
            }
            Directive::Converged { result_tree_digest } => {
                return Ok(TerminalOutcome::Converged { result_tree_digest });
            }
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => {
                return Ok(TerminalOutcome::Escalated {
                    gate,
                    iterations,
                    defects,
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Production port implementations.
// ---------------------------------------------------------------------------

impl StatePort for super::persistence::ExecutionStateRepo {
    async fn insert_dispatched(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
        stage_id: Uuid,
        input_digests: &[String],
    ) -> Result<DispatchState, ExecutionStateError> {
        Self::insert_dispatched(
            self,
            request_id,
            stage_name,
            attempt,
            stage_id,
            input_digests,
        )
        .await
    }

    async fn complete_operation(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
        verdict: &str,
        disposition: CompletionDisposition,
        outputs: &[OperationOutput],
        claims: &[PendingClaim],
    ) -> Result<(), ExecutionStateError> {
        Self::complete_operation(
            self,
            request_id,
            stage_name,
            attempt,
            verdict,
            disposition,
            outputs,
            claims,
        )
        .await
    }

    async fn completed_operation(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
    ) -> Result<Option<CompletedOperation>, ExecutionStateError> {
        Self::completed_operation(self, request_id, stage_name, attempt).await
    }

    async fn claim(
        &self,
        request_id: Uuid,
        key: &str,
        digest: &str,
    ) -> Result<(), ExecutionStateError> {
        Self::claim(self, request_id, key, digest)
            .await
            .map(|_| ())
            .map_err(ExecutionStateError::Claim)
    }

    async fn claimed_digest(
        &self,
        request_id: Uuid,
        key: &str,
    ) -> Result<Option<String>, ExecutionStateError> {
        Self::claimed_digest(self, request_id, key).await
    }
}

impl BlobPort for artifact_store::ArtifactStore {
    async fn get(&self, digest: &str) -> Result<Option<Vec<u8>>, String> {
        Self::get(self, digest)
            .await
            .map(|artifact| artifact.map(|artifact| artifact.content))
            .map_err(|error| error.to_string())
    }

    async fn put(&self, bytes: &[u8], media_type: &str) -> Result<String, String> {
        Self::put(self, bytes, media_type, artifact_store::Provenance::Factory)
            .await
            .map_err(|error| error.to_string())
    }
}

impl EvidencePort for evidence::EvidenceStore {
    async fn append_idempotent(
        &self,
        _request_id: Uuid,
        envelope: &[u8],
    ) -> Result<(i64, String), String> {
        // `append_idempotent` validates the declared envelope (including
        // the full v2 coded contract) before touching the chain.
        Self::append_idempotent(self, envelope)
            .await
            .map_err(|error| error.to_string())
    }

    async fn append_latest_idempotent(
        &self,
        _request_id: Uuid,
        envelope: &[u8],
    ) -> Result<(i64, String), String> {
        Self::append_latest_idempotent(self, envelope)
            .await
            .map_err(|error| error.to_string())
    }

    async fn append_narration_once(&self, request_id: Uuid, envelope: &[u8]) -> Result<(), String> {
        let records = self
            .get_by_request_id(&request_id.to_string())
            .await
            .map_err(|error| error.to_string())?;
        if records.iter().any(|record| record.envelope == envelope) {
            return Ok(());
        }
        Self::append_latest_idempotent(self, envelope)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

/// The retry-lineage outcome measure (gap #62): a re-armed dispatch names
/// the dead execution it supersedes in every terminal envelope it writes,
/// so the evidence chain carries the lineage without any schema change
/// (outcome measures are free-form strings). A budget-class re-arm
/// (gap #93) additionally carries its verified raise facts in
/// `request.retry_measures`, bound by the callers right beside this one.
fn retry_lineage_measure(request: &ExecutionRequest) -> Option<String> {
    request
        .retry_of
        .map(|dead| format!("execution.retry_of={dead}"))
}

/// Builds the escalated terminal envelope for an admission refusal (FR1):
/// no stages ran, the gate is `admission`, and the defect names the exact
/// failed check. Risk tier fails closed to T3 — classification cannot be
/// read when admission itself refused.
#[must_use]
pub fn admission_failure_envelope(
    request: &ExecutionRequest,
    config: &EngineConfig,
    reason: &str,
) -> Vec<u8> {
    let identity = EnvelopeIdentity {
        request_id: request.request_id,
        planning_request_id: request.planning_request_id,
        workflow_version: config.workflow_version.clone(),
        policy_version: config.policy_version.clone(),
        target_refs: request.target_refs.clone(),
        risk_tier: RiskTier::T3,
        budget_usd: config.budget_usd,
        binding_measures: {
            let mut measures = vec![
                format!(
                    "admission.decomposition_digest={}",
                    request.decomposition_digest
                ),
                format!("admission.ticket_index={}", request.ticket_index),
            ];
            measures.extend(retry_lineage_measure(request));
            measures.extend(request.retry_measures.iter().cloned());
            measures
        },
        consumption: None,
    };
    let outcome = TerminalOutcome::Escalated {
        gate: "admission".to_owned(),
        iterations: 1,
        defects: vec![format!("admission-refused: {reason}")],
    };
    serde_json::to_vec(&build_terminal_envelope(&identity, &[], &outcome))
        .expect("terminal envelope serializes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::tickets::TicketMember;
    use contracts::{Accounting, ModelInvocation};
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn digest_of(byte: u8) -> String {
        format!("sha256:{}", format!("{byte:02x}").repeat(32))
    }

    fn request() -> ExecutionRequest {
        ExecutionRequest {
            request_id: Uuid::now_v7(),
            planning_request_id: Uuid::now_v7(),
            approval_id: "approval-1".to_owned(),
            asserted_plan_digest: digest_of(0xa0),
            decomposition_digest: digest_of(0xa1),
            ticket_index: 0,
            parent_ticket_id: "SALSA-2".to_owned(),
            target_refs: vec![format!("mario-guerra/mambo@{}", "a".repeat(40))],
            retry_of: None,
            retry_measures: Vec::new(),
        }
    }

    fn admission() -> Admission {
        Admission {
            target: crate::execution::admission::TargetBinding {
                repository: "mario-guerra/mambo".to_owned(),
                pinned_ref: "a".repeat(40),
            },
            ticket: TicketMember {
                id: "SALSA-2-11-A".to_owned(),
                index: 0,
                bytes: b"# SALSA-2-11-A: member\n".to_vec(),
                digest: digest_of(0xb0),
            },
            ticket_digest: digest_of(0xb0),
            test_command_digest: digest_of(0xb1),
            verify_command_digest: digest_of(0xb2),
            decomposition_digest: digest_of(0xa1),
            risk_tier: RiskTier::T2,
        }
    }

    fn config() -> EngineConfig {
        EngineConfig {
            limits: LoopLimits {
                review_max_loops: 3,
                test_max_loops: 2,
                verify_max_loops: 3,
            },
            workflow_version: "execution-workflow.v1".to_owned(),
            policy_version: "policy.v1".to_owned(),
            budget_usd: 15.0,
            harness_measures: vec![
                "harness.code=claude".to_owned(),
                "harness.review=codex".to_owned(),
                "harness.fix=codex".to_owned(),
            ],
        }
    }

    fn invocation() -> ModelInvocation {
        ModelInvocation {
            provider: "fake-provider".to_owned(),
            model: "fake-model".to_owned(),
            input_tokens: 10,
            cached_input_tokens: None,
            output_tokens: 5,
            cost_usd: Some(0.01),
            accounting: Accounting::GatewayMetered,
            imputation_method: None,
        }
    }

    // ---------------- fakes ----------------

    #[derive(Default)]
    struct FakeState {
        operations: Mutex<HashMap<(String, i32), FakeOperation>>,
        claims: Mutex<HashMap<String, String>>,
    }

    #[derive(Clone)]
    struct FakeOperation {
        stage_id: Uuid,
        completed: Option<CompletedOperation>,
    }

    fn fixed_time(offset: i64) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::from_timestamp_micros(1_770_000_000_000_000 + offset).unwrap()
    }

    impl FakeState {
        fn claim_inner(
            claims: &mut HashMap<String, String>,
            key: &str,
            digest: &str,
        ) -> Result<(), ExecutionStateError> {
            if let Some(existing) = claims.get(key) {
                if existing == digest {
                    return Ok(());
                }
                return Err(ExecutionStateError::Claim(
                    crate::execution::persistence::ClaimError::DigestMismatch {
                        key: key.to_owned(),
                        existing_digest: existing.clone(),
                        attempted_digest: digest.to_owned(),
                    },
                ));
            }
            claims.insert(key.to_owned(), digest.to_owned());
            Ok(())
        }

        fn seed_dispatched(&self, stage: &str, attempt: i32) {
            self.operations.lock().unwrap().insert(
                (stage.to_owned(), attempt),
                FakeOperation {
                    stage_id: Uuid::now_v7(),
                    completed: None,
                },
            );
        }
    }

    impl StatePort for FakeState {
        async fn insert_dispatched(
            &self,
            _request_id: Uuid,
            stage_name: &str,
            attempt: i32,
            stage_id: Uuid,
            _input_digests: &[String],
        ) -> Result<DispatchState, ExecutionStateError> {
            let mut operations = self.operations.lock().unwrap();
            if let Some(existing) = operations.get(&(stage_name.to_owned(), attempt)) {
                return Ok(match &existing.completed {
                    Some(op) => DispatchState::AlreadyCompleted(op.clone()),
                    None => DispatchState::InDoubt {
                        stage_id: existing.stage_id,
                    },
                });
            }
            operations.insert(
                (stage_name.to_owned(), attempt),
                FakeOperation {
                    stage_id,
                    completed: None,
                },
            );
            Ok(DispatchState::Dispatched { stage_id })
        }

        async fn complete_operation(
            &self,
            _request_id: Uuid,
            stage_name: &str,
            attempt: i32,
            verdict: &str,
            disposition: CompletionDisposition,
            outputs: &[OperationOutput],
            claims: &[PendingClaim],
        ) -> Result<(), ExecutionStateError> {
            let mut claim_map = self.claims.lock().unwrap();
            let staged: HashMap<String, String> = claim_map.clone();
            let mut scratch = staged;
            for claim in claims {
                Self::claim_inner(&mut scratch, &claim.key, &claim.digest)?;
            }
            *claim_map = scratch;
            drop(claim_map);
            let mut operations = self.operations.lock().unwrap();
            let entry = operations
                .get_mut(&(stage_name.to_owned(), attempt))
                .expect("completion of a dispatched operation");
            let sequence = i64::from(attempt);
            entry.completed = Some(CompletedOperation {
                stage_id: entry.stage_id,
                verdict: verdict.to_owned(),
                disposition,
                outputs: outputs.to_vec(),
                dispatched_at: fixed_time(sequence * 2),
                completed_at: fixed_time(sequence * 2 + 1),
            });
            Ok(())
        }

        async fn completed_operation(
            &self,
            _request_id: Uuid,
            stage_name: &str,
            attempt: i32,
        ) -> Result<Option<CompletedOperation>, ExecutionStateError> {
            Ok(self
                .operations
                .lock()
                .unwrap()
                .get(&(stage_name.to_owned(), attempt))
                .and_then(|operation| operation.completed.clone()))
        }

        async fn claim(
            &self,
            _request_id: Uuid,
            key: &str,
            digest: &str,
        ) -> Result<(), ExecutionStateError> {
            Self::claim_inner(&mut self.claims.lock().unwrap(), key, digest)
        }

        async fn claimed_digest(
            &self,
            _request_id: Uuid,
            key: &str,
        ) -> Result<Option<String>, ExecutionStateError> {
            Ok(self.claims.lock().unwrap().get(key).cloned())
        }
    }

    #[derive(Default)]
    struct FakeBlobs {
        content: Mutex<HashMap<String, Vec<u8>>>,
    }

    impl FakeBlobs {
        fn seed(&self, bytes: &[u8]) -> String {
            let digest = artifact_store::digest(bytes);
            self.content
                .lock()
                .unwrap()
                .insert(digest.clone(), bytes.to_vec());
            digest
        }
    }

    impl BlobPort for FakeBlobs {
        async fn get(&self, digest: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.content.lock().unwrap().get(digest).cloned())
        }

        async fn put(&self, bytes: &[u8], _media_type: &str) -> Result<String, String> {
            Ok(self.seed(bytes))
        }
    }

    #[derive(Default)]
    struct FakeEvidence {
        appended: Mutex<Option<Vec<u8>>>,
    }

    impl EvidencePort for FakeEvidence {
        async fn append_idempotent(
            &self,
            _request_id: Uuid,
            envelope: &[u8],
        ) -> Result<(i64, String), String> {
            // Mirror production: the declared envelope must pass the real
            // coded validator before it can enter the chain.
            evidence::validate_declared(envelope).map_err(|error| error.to_string())?;
            let mut slot = self.appended.lock().unwrap();
            if let Some(existing) = slot.as_ref() {
                if existing != envelope {
                    return Err("request already has a different terminal envelope".to_owned());
                }
            } else {
                *slot = Some(envelope.to_vec());
            }
            Ok((1, "hash".to_owned()))
        }

        async fn append_latest_idempotent(
            &self,
            request_id: Uuid,
            envelope: &[u8],
        ) -> Result<(i64, String), String> {
            // The engine's run loop never appends a second terminal; the
            // first-record-keyed semantics suffice for these tests.
            self.append_idempotent(request_id, envelope).await
        }

        async fn append_narration_once(
            &self,
            _request_id: Uuid,
            envelope: &[u8],
        ) -> Result<(), String> {
            evidence::validate_declared(envelope).map_err(|error| error.to_string())?;
            Ok(())
        }
    }

    /// Scripted driver: pops one scripted result per `run_stage` call and
    /// records the dispatch log.
    struct ScriptedDriver {
        script: Vec<Result<DriverStageOutcome, DriverFailure>>,
        log: Vec<(ExecStage, u32)>,
        dispatched_inputs: Vec<Vec<NamedDigest>>,
    }

    impl ScriptedDriver {
        fn new(script: Vec<Result<DriverStageOutcome, DriverFailure>>) -> Self {
            Self {
                script,
                log: Vec::new(),
                dispatched_inputs: Vec::new(),
            }
        }
    }

    fn ok_outcome(
        verdict: StageVerdict,
        artifacts: &[(&str, u8)],
    ) -> Result<DriverStageOutcome, DriverFailure> {
        Ok(DriverStageOutcome {
            verdict,
            artifacts: artifacts
                .iter()
                .map(|(name, byte)| NamedDigest::new(name, &digest_of(*byte)))
                .collect(),
            cleanup_failed: false,
            measures: vec![],
        })
    }

    impl StageDriver for ScriptedDriver {
        async fn run_stage(
            &mut self,
            dispatch: &StageDispatch,
            _stage_id: Uuid,
        ) -> Result<DriverStageOutcome, DriverFailure> {
            self.log.push((dispatch.stage, dispatch.attempt));
            self.dispatched_inputs.push(dispatch.inputs.clone());
            if self.script.is_empty() {
                panic!("driver invoked beyond its script: {:?}", dispatch.stage);
            }
            self.script.remove(0)
        }

        async fn stage_accounting(
            &mut self,
            stage: ExecStage,
            _stage_id: Uuid,
        ) -> Result<StageAccounting, DriverFailure> {
            Ok(match stage {
                ExecStage::Test | ExecStage::Verify => StageAccounting::default(),
                _ => StageAccounting {
                    performer: Some("fake-model".to_owned()),
                    invocations: vec![invocation()],
                },
            })
        }
    }

    use stage_runner::execution::{
        PATCH_ARTIFACT, REVIEW_ARTIFACT, REVIEW_FINDINGS_ARTIFACT, TEST_REPORT_ARTIFACT,
        VERIFY_REPORT_ARTIFACT,
    };

    /// A passing verify round carrying the given report digest byte.
    fn verify_passed(byte: u8) -> Result<DriverStageOutcome, DriverFailure> {
        ok_outcome(StageVerdict::Pass, &[(VERIFY_REPORT_ARTIFACT, byte)])
    }

    #[tokio::test]
    async fn happy_path_converges_claims_and_appends_valid_evidence() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x10)]),
            verify_passed(0x15),
            ok_outcome(
                StageVerdict::Go,
                &[(REVIEW_ARTIFACT, 0x11), (REVIEW_FINDINGS_ARTIFACT, 0x12)],
            ),
            ok_outcome(
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
            ),
        ]);
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();

        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        assert_eq!(
            driver.log,
            vec![
                (ExecStage::Code, 1),
                (ExecStage::Verify, 1),
                (ExecStage::Review, 1),
                (ExecStage::Test, 1)
            ]
        );
        let claims = state.claims.lock().unwrap();
        assert_eq!(
            claims.get("request:code:patch.v1:attempt:1"),
            Some(&digest_of(0x10))
        );
        assert_eq!(
            claims.get("request:verify:verify-report.v1:attempt:1"),
            Some(&digest_of(0x15))
        );
        assert_eq!(
            claims.get("request:test:result-tree.v1:attempt:1"),
            Some(&digest_of(0x14))
        );
        assert_eq!(claims.get(RESULT_TREE_CLAIM_KEY), Some(&digest_of(0x14)));
        drop(claims);

        let value: serde_json::Value = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(value["schema_version"], "evidence-envelope.v2");
        assert_eq!(value["request_type"], "execute");
        assert_eq!(value["outcome"]["status"], "accepted");
        assert_eq!(value["outcome"]["acceptance_basis"][0], "acceptance-tests");
        let measures: Vec<String> = value["outcome"]["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry.as_str().unwrap().to_owned())
            .collect();
        assert!(measures.contains(&format!("result-tree.v1={}", digest_of(0x14))));
        assert!(measures.contains(&format!("admission.ticket_digest={}", digest_of(0xb0))));
        assert!(measures.contains(&"admission.ticket_index=0".to_owned()));
        assert!(measures.contains(&format!(
            "execution.planning_request_id={}",
            request.planning_request_id
        )));
        // SALSA-3-32: the configured harness per probabilistic stage lands
        // in the terminal measures through the schema-conformant free-form
        // channel.
        for expected in [
            "harness.code=claude",
            "harness.review=codex",
            "harness.fix=codex",
        ] {
            assert!(
                measures.contains(&expected.to_owned()),
                "terminal measures must record the configured harness: {measures:?}"
            );
        }
    }

    #[tokio::test]
    async fn test_fail_transforms_fixes_and_converges_second_time() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();

        // Seed the failed test report the transformer must consume.
        let failed_report = serde_json::to_vec(&serde_json::json!({
            "schema_version": "test-report.v2",
            "verdict": "fail",
            "commands": [{
                "argv": ["cargo", "test", "--workspace"],
                "cwd": "crates",
                "exit_code": 101,
                "verdict": "fail",
                "stdout_tail": "",
                "stderr_tail": "error: assertion failed",
            }],
            "failure": "command 1 ([\"cargo\", \"test\", \"--workspace\"] in \"crates\") \
                        failed with exit code 101; subsequent commands did not run",
        }))
        .unwrap();
        let report_digest = blobs.seed(&failed_report);
        let report_byte_digest = report_digest.clone();

        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x10)]),
            verify_passed(0x15),
            ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x12)]),
            // First test run fails with the seeded report digest.
            Ok(DriverStageOutcome {
                verdict: StageVerdict::Fail,
                artifacts: vec![NamedDigest::new(TEST_REPORT_ARTIFACT, &report_byte_digest)],
                measures: vec![],
                cleanup_failed: false,
            }),
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x20)]),
            verify_passed(0x25),
            ok_outcome(
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x22), (RESULT_TREE_ARTIFACT, 0x23)],
            ),
        ]);
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x23)
            }
        );
        // Execution-v2 §5: the QA-provenance fix rides straight back to
        // the test stage after its passing verify — review runs ONCE.
        assert_eq!(
            driver.log,
            vec![
                (ExecStage::Code, 1),
                (ExecStage::Verify, 1),
                (ExecStage::Review, 1),
                (ExecStage::Test, 1),
                (ExecStage::Fix, 1),
                (ExecStage::Verify, 2),
                (ExecStage::Test, 2),
            ]
        );
        // The transformed findings were CAS-persisted and claimed.
        let claims = state.claims.lock().unwrap();
        let findings_digest = claims
            .get("request:test:findings:attempt:1")
            .expect("transformed findings claim")
            .clone();
        drop(claims);
        let findings = blobs
            .content
            .lock()
            .unwrap()
            .get(&findings_digest)
            .cloned()
            .expect("findings bytes in CAS");
        let value: serde_json::Value = serde_json::from_slice(&findings).unwrap();
        assert_eq!(value["verdict"], "HOLD");
        assert_eq!(
            value["findings"][0]["source"],
            "deterministic-test-transformer"
        );
        assert_eq!(value["findings"][0]["test_report"], report_digest);
        assert_eq!(value["findings"][0]["patch"], digest_of(0x10));
    }

    /// A failed `verify-report.v1` fixture: the fmt gate broke, everything
    /// else never ran. Shaped exactly like the stage runner's report.
    fn failed_verify_report() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": "verify-report.v1",
            "profile": "rust",
            "verdict": "fail",
            "commands": [{
                "argv": ["cargo", "fmt", "--check"],
                "cwd": "crates",
                "exit_code": 1,
                "verdict": "fail",
                "duration_ms": 42,
                "stdout": "Diff in src/lib.rs",
                "stderr": "",
                "stdout_digest": "sha256:aa",
                "stderr_digest": "sha256:bb",
            }],
            "failure": "command 1 ([\"cargo\", \"fmt\", \"--check\"] in \"crates\") \
                        failed with exit code 1; subsequent commands did not run",
        }))
        .unwrap()
    }

    /// MAMBO-3-49 AC1 + AC2 + AC5 (engine half, fixtures only — no live
    /// database): the resolved verify-command list is CAS-persisted and its
    /// digest rides every verify dispatch; a verify FAIL transforms into
    /// verify-provenance findings for the fix stage WITHOUT consuming a
    /// review attempt; the passing round then routes to review with the
    /// `verify-report.v1` artifact among the review inputs; and every
    /// verify round is chain-recorded in the terminal's deterministic
    /// checks.
    #[tokio::test]
    async fn verify_fail_transforms_fixes_and_the_clean_round_reaches_review() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();

        // AC5 dispatch half: the verify command the machine dispatches is
        // the registry-resolved, CAS-persisted artifact — resolved here
        // through the SHIPPED loader over the shipped profile shape.
        let registry = br#"
version = "verification-profiles.v1"

[repositories."mario-guerra/mambo"]
profile = "rust"
commands = [
    { argv = ["cargo", "fmt", "--check"], cwd = "crates" },
    { argv = ["cargo", "test", "--workspace"], cwd = "crates" },
]
"#;
        let verify_command_bytes = crate::execution::verification_profiles::resolve_verify_command(
            registry,
            "mario-guerra/mambo",
        )
        .unwrap();
        let verify_command_digest = blobs.seed(&verify_command_bytes);
        let mut admission = admission();
        admission.verify_command_digest = verify_command_digest.clone();

        // Seed the failed verify report the transformer must consume.
        let report_digest = blobs.seed(&failed_verify_report());

        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x10)]),
            // First verify round: unclean (the fmt fixture above).
            Ok(DriverStageOutcome {
                verdict: StageVerdict::Fail,
                artifacts: vec![NamedDigest::new(VERIFY_REPORT_ARTIFACT, &report_digest)],
                measures: vec![],
                cleanup_failed: false,
            }),
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x20)]),
            verify_passed(0x25),
            ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x21)]),
            ok_outcome(
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x22), (RESULT_TREE_ARTIFACT, 0x23)],
            ),
        ]);
        let terminal = run_execution(
            &request,
            &admission,
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x23)
            }
        );
        // AC1: the verify failure routed to fix and back to verify; review
        // ran ONCE, at attempt 1 — no review budget was consumed.
        assert_eq!(
            driver.log,
            vec![
                (ExecStage::Code, 1),
                (ExecStage::Verify, 1),
                (ExecStage::Fix, 1),
                (ExecStage::Verify, 2),
                (ExecStage::Review, 1),
                (ExecStage::Test, 1),
            ]
        );
        // AC5: both verify dispatches carried the CAS-persisted command
        // digest, and the bytes behind it are the resolved registry entry.
        for index in [1, 3] {
            let inputs = &driver.dispatched_inputs[index];
            assert!(
                inputs
                    .iter()
                    .any(|input| input.name == "verify-command"
                        && input.digest == verify_command_digest),
                "verify dispatch {index} must carry the resolved command: {inputs:?}"
            );
        }
        assert_eq!(
            blobs.content.lock().unwrap().get(&verify_command_digest),
            Some(&verify_command_bytes)
        );
        // AC2: the review dispatch consumed the PASSING verify report.
        let review_inputs = &driver.dispatched_inputs[4];
        assert!(
            review_inputs
                .iter()
                .any(|input| input.name == "verify-report" && input.digest == digest_of(0x25)),
            "review input must carry the passing verify report: {review_inputs:?}"
        );

        // The transformed findings were CAS-persisted and claimed under
        // the verify-attempt key with verify provenance.
        let claims = state.claims.lock().unwrap();
        let findings_digest = claims
            .get("request:verify:findings:attempt:1")
            .expect("transformed verify findings claim")
            .clone();
        drop(claims);
        let findings = blobs
            .content
            .lock()
            .unwrap()
            .get(&findings_digest)
            .cloned()
            .expect("findings bytes in CAS");
        let value: serde_json::Value = serde_json::from_slice(&findings).unwrap();
        assert_eq!(value["verdict"], "HOLD");
        assert_eq!(
            value["findings"][0]["source"],
            "deterministic-verify-transformer"
        );
        assert_eq!(value["findings"][0]["verify_report"], report_digest);
        assert_eq!(value["findings"][0]["patch"], digest_of(0x10));

        // Chain evidence: both verify rounds land in the validated
        // terminal's deterministic checks, not in its stage records.
        let envelope: serde_json::Value = serde_json::from_slice(&terminal.envelope).unwrap();
        let checks = envelope["checks"]["deterministic"].as_array().unwrap();
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0]["name"], "verify:attempt:1");
        assert_eq!(checks[0]["result"], "fail");
        // Execution-v2 §7: the detail binds the exact patch additively.
        assert_eq!(
            checks[0]["detail"],
            format!("verify-report.v1={report_digest},patch={}", digest_of(0x10))
        );
        assert_eq!(checks[1]["name"], "verify:attempt:2");
        assert_eq!(checks[1]["result"], "pass");
        assert!(
            envelope["stages"]
                .as_array()
                .unwrap()
                .iter()
                .all(|stage| stage["name"] != "verify"),
            "verify never masquerades as a frozen-vocabulary stage record"
        );
    }

    /// MAMBO-3-49 AC3: `max_loops` CONSECUTIVE verify failures escalate at
    /// the `verify` gate with the named exhaustion reason, and the
    /// escalation is chain-recorded in a terminal that passes the shipped
    /// evidence validator.
    #[tokio::test]
    async fn verify_fail_exhaustion_escalates_and_is_chain_recorded() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let report_digest = blobs.seed(&failed_verify_report());
        let verify_failed = || {
            Ok(DriverStageOutcome {
                verdict: StageVerdict::Fail,
                artifacts: vec![NamedDigest::new(VERIFY_REPORT_ARTIFACT, &report_digest)],
                measures: vec![],
                cleanup_failed: false,
            })
        };
        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x10)]),
            verify_failed(),
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x11)]),
            verify_failed(),
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x12)]),
            verify_failed(),
        ]);
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        match &terminal.outcome {
            TerminalOutcome::Escalated {
                gate,
                iterations,
                defects,
            } => {
                assert_eq!(gate, "verify");
                assert_eq!(*iterations, 3);
                assert_eq!(
                    defects[0],
                    format!(
                        "verify-fail-exhaustion: verify failed 3 consecutive times; \
                         latest report {report_digest}"
                    )
                );
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        // Chain-recorded: the appended terminal (already validated by the
        // evidence port) carries the escalation and all three fail rounds.
        let envelope: serde_json::Value = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(envelope["outcome"]["status"], "escalated");
        assert_eq!(envelope["outcome"]["escalation"]["gate"], "verify");
        assert_eq!(envelope["outcome"]["escalation"]["iterations"], 3);
        let checks = envelope["checks"]["deterministic"].as_array().unwrap();
        assert_eq!(checks.len(), 3);
        assert!(checks.iter().all(|check| check["result"] == "fail"));
    }

    #[tokio::test]
    async fn in_doubt_operation_escalates_without_redispatch() {
        let request = request();
        let state = FakeState::default();
        state.seed_dispatched("code", 1);
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![]);
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        match terminal.outcome {
            TerminalOutcome::Escalated { gate, defects, .. } => {
                assert_eq!(gate, "code");
                assert!(defects[0].contains("in-doubt-operation"));
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        assert!(driver.log.is_empty(), "runner must never be re-invoked");
        let value: serde_json::Value = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(value["outcome"]["status"], "escalated");
        assert_eq!(value["stages"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn cleanup_failed_completes_claims_then_escalates() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![Ok(DriverStageOutcome {
            verdict: StageVerdict::Report,
            artifacts: vec![NamedDigest::new(PATCH_ARTIFACT, &digest_of(0x10))],
            measures: vec![],
            cleanup_failed: true,
        })]);
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        match &terminal.outcome {
            TerminalOutcome::Escalated { gate, defects, .. } => {
                assert_eq!(gate, "code");
                assert!(defects[0].contains("cleanup-failed"));
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        // Primary work is persisted, claimed, and recorded in evidence.
        assert_eq!(
            state
                .claims
                .lock()
                .unwrap()
                .get("request:code:patch.v1:attempt:1"),
            Some(&digest_of(0x10))
        );
        let value: serde_json::Value = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(value["stages"].as_array().unwrap().len(), 1);
        assert_eq!(value["stages"][0]["verdict"], "report");
    }

    #[tokio::test]
    async fn stage_failure_escalates_and_leaves_operation_dispatched() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![Err(DriverFailure {
            taxonomy: "tooling".to_owned(),
            detail: "sandbox provisioning failed".to_owned(),
        })]);
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        match &terminal.outcome {
            TerminalOutcome::Escalated { gate, defects, .. } => {
                assert_eq!(gate, "code");
                assert!(defects[0].contains("stage-failure"));
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        // The operation row stays dispatched: a replay reports in-doubt.
        let operations = state.operations.lock().unwrap();
        assert!(
            operations
                .get(&("code".to_owned(), 1))
                .unwrap()
                .completed
                .is_none()
        );
    }

    #[tokio::test]
    async fn replay_after_completion_reuses_durable_outcomes_and_identical_bytes() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let script = vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x10)]),
            verify_passed(0x15),
            ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x12)]),
            ok_outcome(
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
            ),
        ];
        let mut driver = ScriptedDriver::new(script);
        let first = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();

        // Replay with an EMPTY script: any runner invocation would panic.
        let mut replay_driver = ScriptedDriver::new(vec![]);
        let second = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut replay_driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        assert!(replay_driver.log.is_empty());
        assert_eq!(
            first.envelope, second.envelope,
            "terminal bytes must be identical"
        );
        assert_eq!(first.outcome, second.outcome);
    }

    #[tokio::test]
    async fn review_exhaustion_escalates_with_review_gate() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x10)]),
            verify_passed(0x31),
            ok_outcome(StageVerdict::Hold, &[(REVIEW_FINDINGS_ARTIFACT, 0x11)]),
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x12)]),
            verify_passed(0x32),
            ok_outcome(StageVerdict::Hold, &[(REVIEW_FINDINGS_ARTIFACT, 0x13)]),
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x14)]),
            verify_passed(0x33),
            ok_outcome(StageVerdict::Hold, &[(REVIEW_FINDINGS_ARTIFACT, 0x15)]),
        ]);
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        match &terminal.outcome {
            TerminalOutcome::Escalated {
                gate, iterations, ..
            } => {
                assert_eq!(gate, "review");
                assert_eq!(*iterations, 3);
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        let value: serde_json::Value = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(value["outcome"]["escalation"]["gate"], "review");
        assert_eq!(value["outcome"]["escalation"]["iterations"], 3);
    }

    #[test]
    fn admission_failure_envelope_is_escalated_valid_and_stageless() {
        let request = request();
        let bytes = admission_failure_envelope(&request, &config(), "planning did not converge");
        evidence::validate_declared(&bytes).expect("admission-failure envelope must validate");
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["outcome"]["status"], "escalated");
        assert_eq!(value["outcome"]["escalation"]["gate"], "admission");
        assert_eq!(value["stages"].as_array().unwrap().len(), 0);
        assert_eq!(value["policy"]["risk_tier"], "T3");
        assert!(
            value["outcome"]["escalation"]["defects"][0]
                .as_str()
                .unwrap()
                .contains("planning did not converge")
        );
    }

    /// Gap #62: a re-armed dispatch names the dead execution it supersedes
    /// in its terminal measures; a plain dispatch carries no such measure.
    #[test]
    fn retry_lineage_measure_lands_in_terminal_measures() {
        let mut request = request();
        let bytes = admission_failure_envelope(&request, &config(), "refused");
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let measures = value["outcome"]["measures"].as_array().unwrap().clone();
        assert!(
            !measures
                .iter()
                .any(|m| m.as_str().unwrap().starts_with("execution.retry_of=")),
            "plain dispatch must not claim retry lineage: {measures:?}"
        );

        let dead = Uuid::now_v7();
        request.retry_of = Some(dead);
        let bytes = admission_failure_envelope(&request, &config(), "refused");
        evidence::validate_declared(&bytes).expect("retry envelope must validate");
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let measures = value["outcome"]["measures"].as_array().unwrap();
        assert!(
            measures
                .iter()
                .any(|m| m.as_str().unwrap() == format!("execution.retry_of={dead}")),
            "retry dispatch must record lineage: {measures:?}"
        );
    }

    /// Gap #93: a budget-class re-arm's verified raise facts ride the
    /// request as free-form measures and land in the terminal evidence
    /// right beside the `execution.retry_of` lineage — no schema change.
    #[test]
    fn budget_raise_measures_land_alongside_the_retry_lineage() {
        let mut request = request();
        let dead = Uuid::now_v7();
        request.retry_of = Some(dead);
        request.retry_measures = vec![
            "execution.budget_rearm.stage=review".to_owned(),
            "execution.budget_rearm.old_ceiling_usd=20.00".to_owned(),
            "execution.budget_rearm.spend_at_death_usd=19.75".to_owned(),
            "execution.budget_rearm.new_ceiling_usd=40.00".to_owned(),
        ];
        let bytes = admission_failure_envelope(&request, &config(), "refused");
        evidence::validate_declared(&bytes).expect("budget re-arm envelope must validate");
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let measures: Vec<&str> = value["outcome"]["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m.as_str().unwrap())
            .collect();
        assert!(measures.contains(&format!("execution.retry_of={dead}").as_str()));
        for expected in &request.retry_measures {
            assert!(
                measures.contains(&expected.as_str()),
                "raise fact {expected} must land in terminal measures: {measures:?}"
            );
        }
    }

    /// MAMBO-3-52 criterion 3: the forwarded prior-take finding digests
    /// ride the free-form retry measures into every terminal envelope the
    /// new execution writes, in order — so which findings were forwarded
    /// stays recoverable from the new execution's evidence trail alone.
    #[test]
    fn forwarded_finding_measures_land_alongside_the_retry_lineage() {
        let mut request = request();
        let dead = Uuid::now_v7();
        request.retry_of = Some(dead);
        request.retry_measures = vec![
            format!(
                "{}=sha256:{}",
                crate::execution::RETRY_MEASURE_PRIOR_TAKE_FINDING,
                "a".repeat(64)
            ),
            format!(
                "{}=sha256:{}",
                crate::execution::RETRY_MEASURE_PRIOR_TAKE_FINDING,
                "b".repeat(64)
            ),
        ];
        let bytes = admission_failure_envelope(&request, &config(), "refused");
        evidence::validate_declared(&bytes).expect("re-arm envelope must validate");
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let measures: Vec<&str> = value["outcome"]["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m.as_str().unwrap())
            .collect();
        assert!(measures.contains(&format!("execution.retry_of={dead}").as_str()));
        let forwarded: Vec<&str> = measures
            .iter()
            .copied()
            .filter(|measure| {
                measure.starts_with(crate::execution::RETRY_MEASURE_PRIOR_TAKE_FINDING)
            })
            .collect();
        assert_eq!(
            forwarded,
            request
                .retry_measures
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            "forwarded digests must land in terminal measures, in order"
        );
    }

    /// MAMBO-V2-08: a test-stage driver that consumes the engine-prepared
    /// machine state exactly as the production wiring does — converting it
    /// through [`crate::execution::wiring::bar_context`] and assessing the
    /// REAL verify-receipt conjunct — then emits runner bar measures.
    struct BarAwareDriver {
        script: Vec<Result<DriverStageOutcome, DriverFailure>>,
        prepared: Vec<TestBarInputs>,
    }

    impl BarAwareDriver {
        fn pre_test_script() -> Vec<Result<DriverStageOutcome, DriverFailure>> {
            vec![
                ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x10)]),
                verify_passed(0x15),
                ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x12)]),
            ]
        }
    }

    impl StageDriver for BarAwareDriver {
        fn prepare_test_bar(&mut self, inputs: TestBarInputs) {
            self.prepared.push(inputs);
        }

        async fn run_stage(
            &mut self,
            dispatch: &StageDispatch,
            _stage_id: Uuid,
        ) -> Result<DriverStageOutcome, DriverFailure> {
            if dispatch.stage != ExecStage::Test {
                assert!(!self.script.is_empty(), "driver invoked beyond its script");
                return self.script.remove(0);
            }
            let inputs = self
                .prepared
                .last()
                .cloned()
                .expect("the engine prepares the bar before every fresh test dispatch");
            let context = crate::execution::wiring::bar_context(Some(inputs));
            let candidate = dispatch
                .inputs
                .iter()
                .find(|input| input.name == "patch")
                .expect("the test dispatch carries the candidate patch")
                .digest
                .clone();
            // The REAL conjunct over the threaded receipts: it must see
            // the session's verify receipt, not the fail-closed default.
            let receipt =
                stage_runner::bar::verify_receipt_conjunct(&context.verify_checks, &candidate)
                    .expect("the threaded verify receipt satisfies the bar-met conjunct");
            assert_eq!(
                receipt,
                digest_of(0x15),
                "the receipt names the verify report"
            );
            let outcome = stage_runner::bar::ClauseOutcome {
                clause: stage_runner::bar::BarClause {
                    id: "unit".to_owned(),
                    class: stage_runner::bar::ClauseClass::Functional,
                    retries: 0,
                },
                passed: true,
                retries_used: 0,
            };
            let measures = vec![
                outcome.measure(context.test_attempt),
                stage_runner::bar::continuity_ledger_measure(
                    context.test_attempt,
                    &digest_of(0x44),
                ),
                // Exact duplicate: must land in the envelope exactly once.
                outcome.measure(context.test_attempt),
            ];
            Ok(DriverStageOutcome {
                verdict: StageVerdict::Pass,
                artifacts: vec![
                    NamedDigest::new(TEST_REPORT_ARTIFACT, &digest_of(0x13)),
                    NamedDigest::new(RESULT_TREE_ARTIFACT, &digest_of(0x14)),
                ],
                cleanup_failed: false,
                measures,
            })
        }

        async fn stage_accounting(
            &mut self,
            stage: ExecStage,
            _stage_id: Uuid,
        ) -> Result<StageAccounting, DriverFailure> {
            Ok(match stage {
                ExecStage::Test | ExecStage::Verify => StageAccounting::default(),
                _ => StageAccounting {
                    performer: Some("fake-model".to_owned()),
                    invocations: vec![invocation()],
                },
            })
        }
    }

    #[tokio::test]
    async fn test_round_threads_machine_state_to_bar_and_runner_measures_to_envelope() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = BarAwareDriver {
            script: BarAwareDriver::pre_test_script(),
            prepared: Vec::new(),
        };
        let terminal = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );

        // The engine prepared exactly one bar, from real machine state.
        assert_eq!(driver.prepared.len(), 1);
        let prepared = &driver.prepared[0];
        assert_eq!(prepared.test_attempt, 1);
        assert_eq!(
            prepared.publication_branch,
            Some(format!("mambo/{}", request.request_id)),
            "the continuity ledger receives the session's publication branch"
        );
        assert_eq!(prepared.verify_checks.len(), 1);
        let receipt = &prepared.verify_checks[0];
        assert_eq!(receipt.name, "verify:attempt:1");
        assert!(receipt.passed);
        assert_eq!(
            receipt.detail.as_deref(),
            Some(
                format!(
                    "verify-report.v1={},patch={}",
                    digest_of(0x15),
                    digest_of(0x10)
                )
                .as_str()
            ),
            "the receipt carries the two-field detail the conjunct matches"
        );
        assert!(prepared.prior_clause_outcomes.is_empty());

        // The runner's measures became durable atomically with completion.
        let claims = state.claims.lock().unwrap();
        assert!(
            claims.contains_key("request:test:measures:attempt:1"),
            "the measures claim rides the completion transaction"
        );
        drop(claims);

        // The envelope's outcome.measures carries the runner's bar.clause.*
        // and continuity.ledger:* measures, exact duplicates removed.
        let value: serde_json::Value = serde_json::from_slice(&terminal.envelope).unwrap();
        let measures: Vec<String> = value["outcome"]["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry.as_str().unwrap().to_owned())
            .collect();
        let clause_measure = "bar.clause.unit:test-attempt-1=pass(retries=0)".to_owned();
        assert_eq!(
            measures
                .iter()
                .filter(|measure| **measure == clause_measure)
                .count(),
            1,
            "the duplicated clause measure lands exactly once: {measures:?}"
        );
        assert!(
            measures.contains(&format!(
                "continuity.ledger:test-attempt-1={}",
                digest_of(0x44)
            )),
            "the continuity-ledger digest measure lands verbatim: {measures:?}"
        );
    }

    #[tokio::test]
    async fn replay_rebuilds_the_identical_envelope_with_runner_measures() {
        let request = request();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = BarAwareDriver {
            script: BarAwareDriver::pre_test_script(),
            prepared: Vec::new(),
        };
        let first = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        // Replay over the same durable state: no stage re-runs (an empty
        // script panics on any dispatch), and the measures recovered from
        // the durable claim rebuild byte-identical evidence — the
        // idempotent append (which refuses differing bytes) accepts it.
        let mut replay_driver = BarAwareDriver {
            script: Vec::new(),
            prepared: Vec::new(),
        };
        let second = run_execution(
            &request,
            &admission(),
            None,
            &config(),
            &mut replay_driver,
            &state,
            &blobs,
            &evidence_port,
        )
        .await
        .unwrap();
        assert_eq!(first.envelope, second.envelope);
        assert!(replay_driver.prepared.is_empty(), "replays prepare no bar");
    }

    #[test]
    fn absent_machine_state_keeps_the_bar_fail_closed() {
        // A genuinely absent preparation converts to the default context…
        let context = crate::execution::wiring::bar_context(None);
        assert_eq!(context, stage_runner::bar::BarContext::default());
        // …whose REAL verify-receipt conjunct refuses bar-met.
        let refusal =
            stage_runner::bar::verify_receipt_conjunct(&context.verify_checks, &digest_of(0x10))
                .unwrap_err();
        assert!(
            refusal.contains("no verify:attempt:<N> record exists"),
            "the default context refuses with the no-receipt reason: {refusal}"
        );
    }
}
