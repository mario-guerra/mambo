//! Test-stage resume for HumanVerdict accepts of pre-test escalations
//! (SALSA-3-39).
//!
//! When an execution request escalates BEFORE its deterministic test stage
//! ran (gate `code`, `review`, or `fix`) and the operator accepts the
//! escalation, the candidate patch exists but was never tested — and the
//! factory refuses to publish untested bytes. This module resumes the
//! workflow at the test stage ONLY: the human verdict stands as the review
//! verdict (recorded by the disposition record and the resume-basis
//! narration), the recorded patch is re-dispatched to the deterministic
//! test runner, and a pass mints the `request:result-tree:v1` claim through
//! [`super::engine::completion_claims`] — the exact rule the normal path
//! uses — so `salsa publish` admits the candidate with no admission-rule
//! changes.
//!
//! Fail-closed boundaries:
//! - Only pre-test gates are resumable ([`RESUMABLE_GATES`]). A test-gate
//!   escalation already ran its test; accepting it records the disposition
//!   and nothing else. An admission-gate escalation admitted nothing.
//! - A FAILING resumed test terminates with a fresh escalation at the
//!   `test` gate. That gate is not resumable, so accept/resume cannot loop.
//! - Every fact the resume dispatches is durable: the patch digest comes
//!   from completed operation rows, the test command is re-derived from the
//!   committed registry exactly like admission (E-04), and the terminal
//!   envelope is rebuilt from the escalated terminal's bytes plus durable
//!   operation rows — replays converge on identical bytes.

use contracts::{
    AcceptanceBasis, EscalationRecordV1, EvidenceEnvelopeV2, EvidenceOutcomeV2,
    EvidenceRequestTypeV1, OutcomeStatus, StageNameV1, StageVerdict,
};
use stage_runner::execution::{RESULT_TREE_ARTIFACT, TEST_REPORT_ARTIFACT};
use uuid::Uuid;

use super::{
    engine::{
        DriverFailure, EngineError, EvidencePort, ExecutionTerminal, StageDriver, StatePort,
        completion_claims, parse_verdict,
    },
    machine::{
        CompletedStageRecord, ExecStage, MachineError, NamedDigest, StageDispatch, TerminalOutcome,
        stage_record,
    },
    persistence::{CompletionDisposition, DispatchState, OperationOutput},
};

/// Escalation gates raised BEFORE the test stage ran. Only these resume:
/// `test` already ran its test, and `admission` admitted nothing.
pub const RESUMABLE_GATES: [&str; 3] = ["code", "review", "fix"];

/// The exact narration-measure grammar the ticket freezes:
/// `resume-basis: HumanVerdict <disposition digest>`.
pub const RESUME_BASIS_PREFIX: &str = "resume-basis: HumanVerdict ";

/// The resume-basis measure citing the accepted disposition document.
#[must_use]
pub fn resume_basis_measure(disposition_digest: &str) -> String {
    format!("{RESUME_BASIS_PREFIX}{disposition_digest}")
}

/// The durable resume request `salsa escalation resolve` submits to the
/// `ExecutionResumeWorkflow` after appending an accepted disposition.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionResumeRequest {
    /// The execution request whose escalation was accepted.
    pub request_id: Uuid,
    /// CAS digest of the accepted disposition document — the resume basis.
    pub disposition_digest: String,
}

/// The pre-test gate of a resumable escalated execution terminal, or
/// `None` when the envelope is not an escalated execute terminal at a
/// resumable gate. Fail-closed: anything unexpected is not resumable.
#[must_use]
pub fn resumable_gate(envelope: &EvidenceEnvelopeV2) -> Option<&str> {
    if envelope.request_type != EvidenceRequestTypeV1::Execute
        || envelope.outcome.status != OutcomeStatus::Escalated
    {
        return None;
    }
    let gate = envelope.outcome.escalation.as_ref()?.gate.as_str();
    RESUMABLE_GATES.contains(&gate).then_some(gate)
}

/// The attempt number for the resumed test dispatch: one past the highest
/// test attempt the escalated terminal records (prior test-FAIL loops may
/// have dispatched the test stage before a later pre-test escalation).
#[must_use]
pub fn next_test_attempt(escalated: &EvidenceEnvelopeV2) -> u32 {
    let highest = escalated
        .stages
        .iter()
        .filter(|stage| stage.name == StageNameV1::Test)
        .map(|stage| stage.attempts)
        .max()
        .unwrap_or(0);
    u32::try_from(highest).map_or(u32::MAX, |attempt| attempt.saturating_add(1))
}

/// Everything a resume dispatch needs, all durable: the escalated terminal
/// (from the evidence chain), the accepted disposition digest, the
/// recovered patch digest (completed operation rows), the re-derived test
/// command digest (committed registry, CAS-idempotent), and the attempt.
#[derive(Debug, Clone, PartialEq)]
pub struct ResumeFacts {
    pub escalated: EvidenceEnvelopeV2,
    pub disposition_digest: String,
    pub patch_digest: String,
    pub test_command_digest: String,
    pub attempt: u32,
}

/// The resume-basis narration record: appended between the disposition
/// record and the resumed terminal, it narrates that a HumanVerdict accept
/// resumed the workflow at the test stage. Shape mirrors the evidence
/// store's consumption narration: provenance, policy, economics, and
/// request type carry forward; stages are empty; the outcome is `pending`
/// because the narration neither concludes nor re-adjudicates the request.
#[must_use]
pub fn resume_narration_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
) -> EvidenceEnvelopeV2 {
    let mut envelope = escalated.clone();
    envelope.stages = Vec::new();
    envelope.compensations = None;
    envelope.checks = None;
    envelope.decisions = None;
    envelope.approvals = None;
    envelope.consumptions = None;
    envelope.pull_request = None;
    envelope.release = None;
    envelope.outcome = EvidenceOutcomeV2 {
        status: OutcomeStatus::Pending,
        acceptance_basis: None,
        measures: Some(vec![resume_basis_measure(disposition_digest)]),
        escalation: None,
        disposition: None,
    };
    envelope
}

/// The resumed terminal envelope: the escalated terminal's durable facts
/// (provenance, stages, policy, economics, consumptions, binding measures)
/// plus the resumed test stage record and the new outcome. Pure function
/// of chain bytes and durable operation rows — replays serialize
/// identically. The test stage is deterministic and adds no model cost,
/// so economics carry forward unchanged.
///
/// A pass is accepted under BOTH bases: `acceptance-tests` (the
/// deterministic test passed) and `human-verdict` (the review verdict is
/// the operator's accept, cited by the resume-basis measure). A fail (or a
/// driver failure / in-doubt dispatch, which carry no stage record)
/// escalates fresh at the non-resumable `test` gate.
#[must_use]
pub fn resumed_terminal_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
    test_stage: Option<&CompletedStageRecord>,
    outcome: &TerminalOutcome,
) -> EvidenceEnvelopeV2 {
    let mut envelope = escalated.clone();
    if let Some(stage) = test_stage {
        envelope.stages.push(stage_record(stage));
    }
    let mut measures = escalated.outcome.measures.clone().unwrap_or_default();
    measures.push(resume_basis_measure(disposition_digest));
    envelope.outcome = match outcome {
        TerminalOutcome::Converged { result_tree_digest } => {
            measures.push(format!("result-tree.v1={result_tree_digest}"));
            EvidenceOutcomeV2 {
                status: OutcomeStatus::Accepted,
                acceptance_basis: Some(vec![
                    AcceptanceBasis::AcceptanceTests,
                    AcceptanceBasis::HumanVerdict,
                ]),
                measures: Some(measures),
                escalation: None,
                disposition: None,
            }
        }
        TerminalOutcome::Escalated {
            gate,
            iterations,
            defects,
        } => EvidenceOutcomeV2 {
            status: OutcomeStatus::Escalated,
            acceptance_basis: None,
            measures: Some(measures),
            escalation: Some(EscalationRecordV1 {
                gate: gate.clone(),
                iterations: (*iterations).max(1),
                defects: if defects.is_empty() {
                    vec![format!("escalation-without-named-defects: {gate}")]
                } else {
                    defects.clone()
                },
                disposition: None,
            }),
            disposition: None,
        },
    };
    envelope
}

/// Drives one resumed test dispatch to the resumed terminal envelope,
/// under the engine's crash-safety protocol (E-SALSA-2-11-05): dispatch
/// row before the runner, completion + claims in one transaction, terminal
/// rebuilt from durable rows only. The narration record is appended before
/// the dispatch so the chain reads disposition → narration → terminal.
pub async fn run_test_resume<D, S, E>(
    facts: &ResumeFacts,
    driver: &mut D,
    state: &S,
    evidence: &E,
) -> Result<ExecutionTerminal, EngineError>
where
    D: StageDriver,
    S: StatePort,
    E: EvidencePort,
{
    let request_id = facts.escalated.request_id;
    let narration = resume_narration_envelope(&facts.escalated, &facts.disposition_digest);
    let narration_bytes = serde_json::to_vec(&narration)
        .map_err(|error| EngineError::Protocol(format!("narration serialization: {error}")))?;
    evidence
        .append_narration_once(request_id, &narration_bytes)
        .await
        .map_err(EngineError::Evidence)?;

    let dispatch = StageDispatch {
        stage: ExecStage::Test,
        attempt: facts.attempt,
        inputs: vec![
            NamedDigest::new("patch", &facts.patch_digest),
            NamedDigest::new("test-command", &facts.test_command_digest),
        ],
    };
    let (terminal_outcome, test_stage) =
        resumed_test_operation(facts, &dispatch, driver, state).await?;

    let envelope = resumed_terminal_envelope(
        &facts.escalated,
        &facts.disposition_digest,
        test_stage.as_ref(),
        &terminal_outcome,
    );
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| EngineError::Protocol(format!("envelope serialization: {error}")))?;
    let (evidence_seq, evidence_hash) = evidence
        .append_latest_idempotent(request_id, &bytes)
        .await
        .map_err(EngineError::Evidence)?;
    Ok(ExecutionTerminal {
        outcome: terminal_outcome,
        envelope: bytes,
        evidence_seq,
        evidence_hash,
    })
}

/// One resumed test dispatch under the engine's exactly-once protocol,
/// mirroring [`super::engine::run_execution`]'s dispatch arm: driver
/// failures and in-doubt rows escalate at the `test` gate with no stage
/// record; completions (including cleanup-failed ones, E-05) carry the
/// durable stage record.
async fn resumed_test_operation<D, S>(
    facts: &ResumeFacts,
    dispatch: &StageDispatch,
    driver: &mut D,
    state: &S,
) -> Result<(TerminalOutcome, Option<CompletedStageRecord>), EngineError>
where
    D: StageDriver,
    S: StatePort,
{
    let request_id = facts.escalated.request_id;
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
            match driver.run_stage(dispatch, stage_id).await {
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
                    let claims = completion_claims(dispatch, &outcome);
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
                                "completed operation not readable after completion".to_owned(),
                            )
                        })?
                }
                Err(failure) => {
                    // The row stays dispatched: a replay sees in-doubt and
                    // escalates identically.
                    return Ok((escalated_without_record(dispatch, &failure), None));
                }
            }
        }
        DispatchState::AlreadyCompleted(operation) => operation,
        DispatchState::InDoubt { stage_id } => {
            return Ok((
                TerminalOutcome::Escalated {
                    gate: dispatch.stage.as_str().to_owned(),
                    iterations: dispatch.attempt,
                    defects: vec![format!(
                        "in-doubt-operation: {} attempt {} (stage_id {stage_id}) was \
                         dispatched but never completed; refusing to redispatch",
                        dispatch.stage.as_str(),
                        dispatch.attempt
                    )],
                },
                None,
            ));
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
    let record = CompletedStageRecord {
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
    };

    if operation.disposition == CompletionDisposition::CleanupFailed {
        // Primary work is persisted and claimed; the request still
        // terminates escalated (E-05).
        return Ok((
            TerminalOutcome::Escalated {
                gate: dispatch.stage.as_str().to_owned(),
                iterations: dispatch.attempt,
                defects: vec![format!(
                    "cleanup-failed: {} attempt {} completed its primary work but \
                     workspace cleanup failed; artifacts are persisted and claimed",
                    dispatch.stage.as_str(),
                    dispatch.attempt
                )],
            },
            Some(record),
        ));
    }

    let outcome = match verdict {
        StageVerdict::Pass => {
            let result_tree = require(&artifacts, RESULT_TREE_ARTIFACT)?;
            TerminalOutcome::Converged {
                result_tree_digest: result_tree,
            }
        }
        StageVerdict::Fail => {
            let report = require(&artifacts, TEST_REPORT_ARTIFACT)?;
            TerminalOutcome::Escalated {
                gate: dispatch.stage.as_str().to_owned(),
                iterations: dispatch.attempt,
                defects: vec![format!(
                    "resumed-test-failure: test attempt {} failed after a HumanVerdict \
                     accept; report {report}",
                    dispatch.attempt
                )],
            }
        }
        other => {
            return Err(EngineError::Machine(MachineError::UnexpectedEvent(
                format!("resumed test completed with verdict {}", other.as_str()),
            )));
        }
    };
    Ok((outcome, Some(record)))
}

fn escalated_without_record(dispatch: &StageDispatch, failure: &DriverFailure) -> TerminalOutcome {
    TerminalOutcome::Escalated {
        gate: dispatch.stage.as_str().to_owned(),
        iterations: dispatch.attempt,
        defects: vec![format!(
            "stage-failure ({}): {}",
            failure.taxonomy, failure.detail
        )],
    }
}

fn require(artifacts: &[NamedDigest], name: &str) -> Result<String, EngineError> {
    artifacts
        .iter()
        .find(|artifact| artifact.name == name)
        .map(|artifact| artifact.digest.clone())
        .ok_or_else(|| {
            EngineError::Machine(MachineError::MissingArtifact {
                stage: "test",
                name: name.to_owned(),
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::engine::{DriverStageOutcome, StageAccounting};
    use crate::execution::machine::RESULT_TREE_CLAIM_KEY;
    use crate::execution::persistence::{CompletedOperation, ExecutionStateError, PendingClaim};
    use contracts::{Economics, PolicyRecord, Provenance, RiskTier};
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn digest_of(byte: u8) -> String {
        format!("sha256:{}", format!("{byte:02x}").repeat(32))
    }

    fn escalated_fixture(gate: &str) -> EvidenceEnvelopeV2 {
        EvidenceEnvelopeV2 {
            schema_version: contracts::EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
            request_id: Uuid::now_v7(),
            request_type: EvidenceRequestTypeV1::Execute,
            provenance: Provenance {
                workflow_version: "execution-workflow.v1".to_owned(),
                policy_version: "policy.v1".to_owned(),
                skill_versions: None,
                context_sources: None,
                target_refs: Some(vec![format!("mario-guerra/salsa@{}", "a".repeat(40))]),
            },
            stages: vec![],
            compensations: None,
            checks: None,
            policy: PolicyRecord {
                risk_tier: RiskTier::T2,
                tier_raised: None,
                decisions: vec![],
                exceptions: None,
            },
            economics: Economics {
                model_cost_usd: 0.5,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization: 0.05,
            },
            decisions: None,
            approvals: None,
            consumptions: None,
            pull_request: None,
            release: None,
            outcome: EvidenceOutcomeV2 {
                status: OutcomeStatus::Escalated,
                acceptance_basis: None,
                measures: Some(vec![format!("admission.ticket_digest={}", digest_of(0xb0))]),
                escalation: Some(EscalationRecordV1 {
                    gate: gate.to_owned(),
                    iterations: 1,
                    defects: vec!["review-no-go: unaddressed defect".to_owned()],
                    disposition: None,
                }),
                disposition: None,
            },
        }
    }

    fn facts(gate: &str) -> ResumeFacts {
        ResumeFacts {
            escalated: escalated_fixture(gate),
            disposition_digest: digest_of(0xd0),
            patch_digest: digest_of(0x10),
            test_command_digest: digest_of(0x20),
            attempt: 1,
        }
    }

    // ---------------- eligibility ----------------

    #[test]
    fn pre_test_gates_are_resumable_and_nothing_else_is() {
        for gate in RESUMABLE_GATES {
            assert_eq!(resumable_gate(&escalated_fixture(gate)), Some(gate));
        }
        // Post-test and admission gates never resume.
        assert_eq!(resumable_gate(&escalated_fixture("test")), None);
        assert_eq!(resumable_gate(&escalated_fixture("admission")), None);
        // Non-execute requests never resume.
        let mut plan = escalated_fixture("review");
        plan.request_type = EvidenceRequestTypeV1::Plan;
        assert_eq!(resumable_gate(&plan), None);
        // Non-escalated outcomes never resume.
        let mut accepted = escalated_fixture("review");
        accepted.outcome.status = OutcomeStatus::Accepted;
        assert_eq!(resumable_gate(&accepted), None);
        // Escalated without a diagnosis never resumes.
        let mut bare = escalated_fixture("review");
        bare.outcome.escalation = None;
        assert_eq!(resumable_gate(&bare), None);
    }

    #[test]
    fn next_attempt_is_one_without_prior_tests() {
        assert_eq!(next_test_attempt(&escalated_fixture("review")), 1);
    }

    // ---------------- envelope builders ----------------

    #[test]
    fn narration_carries_the_exact_resume_basis_measure_and_validates() {
        let escalated = escalated_fixture("review");
        let narration = resume_narration_envelope(&escalated, &digest_of(0xd0));
        assert_eq!(narration.outcome.status, OutcomeStatus::Pending);
        assert!(narration.stages.is_empty());
        assert_eq!(narration.request_type, EvidenceRequestTypeV1::Execute);
        assert_eq!(
            narration.outcome.measures,
            Some(vec![format!(
                "resume-basis: HumanVerdict {}",
                digest_of(0xd0)
            )])
        );
        let bytes = serde_json::to_vec(&narration).unwrap();
        evidence::validate_declared(&bytes).expect("narration passes the declared validator");
    }

    fn fixed_time(offset: i64) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::from_timestamp_micros(1_770_000_000_000_000 + offset).unwrap()
    }

    fn test_stage_record(attempt: u32, verdict: StageVerdict) -> CompletedStageRecord {
        CompletedStageRecord {
            stage: ExecStage::Test,
            stage_id: Uuid::now_v7(),
            attempt,
            verdict,
            started_at: fixed_time(0),
            ended_at: fixed_time(1),
            inputs: vec![
                NamedDigest::new("patch", &digest_of(0x10)),
                NamedDigest::new("test-command", &digest_of(0x20)),
            ],
            artifacts: vec![
                NamedDigest::new(TEST_REPORT_ARTIFACT, &digest_of(0x13)),
                NamedDigest::new(RESULT_TREE_ARTIFACT, &digest_of(0x14)),
            ],
            invocations: vec![],
            performer: None,
        }
    }

    #[test]
    fn next_attempt_is_one_past_the_highest_prior_test_attempt() {
        let mut escalated = escalated_fixture("fix");
        escalated
            .stages
            .push(stage_record(&test_stage_record(1, StageVerdict::Fail)));
        escalated
            .stages
            .push(stage_record(&test_stage_record(2, StageVerdict::Fail)));
        assert_eq!(next_test_attempt(&escalated), 3);
    }

    #[test]
    fn resumed_pass_terminal_is_accepted_under_both_bases_and_validates() {
        let escalated = escalated_fixture("review");
        let stage = test_stage_record(1, StageVerdict::Pass);
        let outcome = TerminalOutcome::Converged {
            result_tree_digest: digest_of(0x14),
        };
        let terminal =
            resumed_terminal_envelope(&escalated, &digest_of(0xd0), Some(&stage), &outcome);
        assert_eq!(terminal.outcome.status, OutcomeStatus::Accepted);
        assert_eq!(
            terminal.outcome.acceptance_basis,
            Some(vec![
                AcceptanceBasis::AcceptanceTests,
                AcceptanceBasis::HumanVerdict
            ])
        );
        // Binding measures carry forward, then the resume basis, then the
        // result tree — so publish admission reads the same measures the
        // normal converged path would record.
        assert_eq!(
            terminal.outcome.measures,
            Some(vec![
                format!("admission.ticket_digest={}", digest_of(0xb0)),
                resume_basis_measure(&digest_of(0xd0)),
                format!("result-tree.v1={}", digest_of(0x14)),
            ])
        );
        assert_eq!(terminal.stages.len(), 1);
        let bytes = serde_json::to_vec(&terminal).unwrap();
        evidence::validate_declared(&bytes).expect("accepted terminal passes the validator");
    }

    #[test]
    fn resumed_fail_terminal_escalates_at_the_test_gate_and_validates() {
        let escalated = escalated_fixture("review");
        let stage = test_stage_record(1, StageVerdict::Fail);
        let outcome = TerminalOutcome::Escalated {
            gate: "test".to_owned(),
            iterations: 1,
            defects: vec![format!(
                "resumed-test-failure: test attempt 1 failed after a HumanVerdict accept; \
                 report {}",
                digest_of(0x13)
            )],
        };
        let terminal =
            resumed_terminal_envelope(&escalated, &digest_of(0xd0), Some(&stage), &outcome);
        assert_eq!(terminal.outcome.status, OutcomeStatus::Escalated);
        assert!(terminal.outcome.acceptance_basis.is_none());
        let escalation = terminal.outcome.escalation.as_ref().unwrap();
        assert_eq!(escalation.gate, "test");
        // The test gate is not in RESUMABLE_GATES, so a later accept of
        // this fresh escalation cannot resume again: no loop.
        assert_eq!(resumable_gate(&terminal), None);
        let bytes = serde_json::to_vec(&terminal).unwrap();
        evidence::validate_declared(&bytes).expect("escalated terminal passes the validator");
    }

    // ---------------- protocol fakes ----------------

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

        fn seed_completed(&self, attempt: i32, verdict: &str, outputs: &[(&str, u8)]) {
            self.operations.lock().unwrap().insert(
                ("test".to_owned(), attempt),
                FakeOperation {
                    stage_id: Uuid::now_v7(),
                    completed: Some(CompletedOperation {
                        stage_id: Uuid::now_v7(),
                        verdict: verdict.to_owned(),
                        disposition: CompletionDisposition::Completed,
                        outputs: outputs
                            .iter()
                            .map(|(name, byte)| OperationOutput {
                                name: (*name).to_owned(),
                                digest: digest_of(*byte),
                            })
                            .collect(),
                        dispatched_at: fixed_time(0),
                        completed_at: fixed_time(1),
                    }),
                },
            );
        }
    }

    impl crate::execution::engine::StatePort for FakeState {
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
            let mut scratch = claim_map.clone();
            for claim in claims {
                Self::claim_inner(&mut scratch, &claim.key, &claim.digest)?;
            }
            *claim_map = scratch;
            drop(claim_map);
            let mut operations = self.operations.lock().unwrap();
            let entry = operations
                .get_mut(&(stage_name.to_owned(), attempt))
                .expect("completion of a dispatched operation");
            entry.completed = Some(CompletedOperation {
                stage_id: entry.stage_id,
                verdict: verdict.to_owned(),
                disposition,
                outputs: outputs.to_vec(),
                dispatched_at: fixed_time(0),
                completed_at: fixed_time(1),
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
    }

    /// Validates every append with the production declared validator,
    /// dedupes narrations byte-identically, and keeps the first terminal.
    #[derive(Default)]
    struct FakeEvidence {
        narrations: Mutex<Vec<Vec<u8>>>,
        terminal: Mutex<Option<Vec<u8>>>,
    }

    impl EvidencePort for FakeEvidence {
        async fn append_idempotent(
            &self,
            _request_id: Uuid,
            _envelope: &[u8],
        ) -> Result<(i64, String), String> {
            unreachable!("the resume path never uses the first-record-keyed append");
        }

        async fn append_latest_idempotent(
            &self,
            _request_id: Uuid,
            envelope: &[u8],
        ) -> Result<(i64, String), String> {
            evidence::validate_declared(envelope).map_err(|error| error.to_string())?;
            let mut slot = self.terminal.lock().unwrap();
            if let Some(existing) = slot.as_ref() {
                if existing != envelope {
                    return Err("latest record differs".to_owned());
                }
            } else {
                *slot = Some(envelope.to_vec());
            }
            Ok((3, "hash".to_owned()))
        }

        async fn append_narration_once(
            &self,
            _request_id: Uuid,
            envelope: &[u8],
        ) -> Result<(), String> {
            evidence::validate_declared(envelope).map_err(|error| error.to_string())?;
            let mut narrations = self.narrations.lock().unwrap();
            if !narrations.iter().any(|existing| existing == envelope) {
                narrations.push(envelope.to_vec());
            }
            Ok(())
        }
    }

    struct ScriptedDriver {
        script: Vec<Result<DriverStageOutcome, DriverFailure>>,
        log: Vec<(ExecStage, u32)>,
    }

    impl ScriptedDriver {
        fn new(script: Vec<Result<DriverStageOutcome, DriverFailure>>) -> Self {
            Self {
                script,
                log: Vec::new(),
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
        })
    }

    impl StageDriver for ScriptedDriver {
        async fn run_stage(
            &mut self,
            dispatch: &StageDispatch,
            _stage_id: Uuid,
        ) -> Result<DriverStageOutcome, DriverFailure> {
            self.log.push((dispatch.stage, dispatch.attempt));
            if self.script.is_empty() {
                panic!("driver invoked beyond its script: {:?}", dispatch.stage);
            }
            self.script.remove(0)
        }

        async fn stage_accounting(
            &mut self,
            _stage: ExecStage,
            _stage_id: Uuid,
        ) -> Result<StageAccounting, DriverFailure> {
            Ok(StageAccounting::default())
        }
    }

    // ---------------- resume protocol ----------------

    #[tokio::test]
    async fn resumed_pass_mints_the_result_tree_claim_and_converges() {
        let facts = facts("review");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![ok_outcome(
            StageVerdict::Pass,
            &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
        )]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        assert_eq!(driver.log, vec![(ExecStage::Test, 1)]);
        // The standard completion rule minted the publish-admission claim.
        let claims = state.claims.lock().unwrap();
        assert_eq!(claims.get(RESULT_TREE_CLAIM_KEY), Some(&digest_of(0x14)));
        // The narration landed before the terminal.
        assert_eq!(evidence_port.narrations.lock().unwrap().len(), 1);
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
    }

    #[tokio::test]
    async fn resumed_fail_escalates_at_the_test_gate_without_a_claim() {
        let facts = facts("code");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![ok_outcome(
            StageVerdict::Fail,
            &[(TEST_REPORT_ARTIFACT, 0x13)],
        )]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        let TerminalOutcome::Escalated { gate, defects, .. } = &terminal.outcome else {
            panic!("expected escalation, got {:?}", terminal.outcome);
        };
        assert_eq!(gate, "test");
        assert!(
            defects[0].starts_with("resumed-test-failure:"),
            "{defects:?}"
        );
        assert!(
            !state
                .claims
                .lock()
                .unwrap()
                .contains_key(RESULT_TREE_CLAIM_KEY),
            "a failing resumed test must not mint the publish claim"
        );
    }

    #[tokio::test]
    async fn replay_converges_from_the_completed_operation_without_the_driver() {
        let facts = facts("review");
        let state = FakeState::default();
        state.seed_completed(
            1,
            "pass",
            &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
        );
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        assert!(driver.log.is_empty(), "replay must not redispatch");
    }

    #[tokio::test]
    async fn in_doubt_dispatch_escalates_without_redispatching() {
        let facts = facts("review");
        let state = FakeState::default();
        // A dispatched-but-never-completed row from a crashed prior run.
        state.operations.lock().unwrap().insert(
            ("test".to_owned(), 1),
            FakeOperation {
                stage_id: Uuid::now_v7(),
                completed: None,
            },
        );
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        let TerminalOutcome::Escalated { gate, defects, .. } = &terminal.outcome else {
            panic!("expected escalation, got {:?}", terminal.outcome);
        };
        assert_eq!(gate, "test");
        assert!(defects[0].starts_with("in-doubt-operation:"), "{defects:?}");
        assert!(driver.log.is_empty());
    }

    #[tokio::test]
    async fn driver_failure_escalates_at_the_test_gate_without_a_stage_record() {
        let facts = facts("fix");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![Err(DriverFailure {
            taxonomy: "sandbox".to_owned(),
            detail: "container died".to_owned(),
        })]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        let TerminalOutcome::Escalated { gate, defects, .. } = &terminal.outcome else {
            panic!("expected escalation, got {:?}", terminal.outcome);
        };
        assert_eq!(gate, "test");
        assert!(
            defects[0].starts_with("stage-failure (sandbox):"),
            "{defects:?}"
        );
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        assert!(
            envelope.stages.is_empty(),
            "a failed dispatch leaves no completed stage to record"
        );
    }

    #[tokio::test]
    async fn passing_without_a_result_tree_is_a_protocol_error() {
        let facts = facts("review");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![ok_outcome(
            StageVerdict::Pass,
            &[(TEST_REPORT_ARTIFACT, 0x13)],
        )]);
        let error = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .expect_err("a pass without result-tree.v1 must not converge");
        assert!(error.to_string().contains("result-tree.v1"), "{error}");
    }
}
