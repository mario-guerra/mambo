//! Execution-leg consistency (SALSA-2-11, E-SALSA-2-11-01 part 3):
//! silent-mutation detection over the final result-tree digest.
//!
//! Plain-data checks, mirroring the crate's style: the CLI performs all IO
//! (claims table, evidence chain, CAS probes) and passes observations here.
//! For each completed execution request the claimed final digest must equal
//! the terminal-evidence digest and resolve in the CAS; a differing digest
//! without a valid lineage document is a check failure.

use contracts::{EvidenceEnvelopeV2, EvidenceRequestTypeV1, OutcomeStatus, StageVerdict};
use serde::{Deserialize, Serialize};

/// The request-scoped idempotency-claim key of the final result tree.
pub const RESULT_TREE_CLAIM_KEY: &str = "request:result-tree:v1";
/// The `outcome.measures` key naming the final result-tree digest.
pub const RESULT_TREE_MEASURE_KEY: &str = "result-tree.v1";

/// The ratified CAS lineage document shape (FR10): exactly three fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineageDocument {
    pub predecessor_digest: String,
    pub successor_digest: String,
    pub reason: String,
}

/// A result-tree digest observed *after* the terminal envelope (a
/// post-finalization mutation), with the lineage-document bytes the
/// mutating record attached — if any could be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultTreeMutation {
    pub digest: String,
    pub lineage: Option<Vec<u8>>,
}

/// Everything the execution check consumes. All IO already happened.
#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionObservation<'a> {
    pub envelope: &'a EvidenceEnvelopeV2,
    /// The digest stored under [`RESULT_TREE_CLAIM_KEY`] for this request,
    /// if the claim exists.
    pub claimed_result_tree: Option<String>,
    /// Whether the claimed digest resolved through a verifying CAS read.
    /// `None` when there was no claim to probe.
    pub claimed_tree_resolves: Option<bool>,
    /// Post-finalization result trees, oldest first.
    pub mutations: &'a [ResultTreeMutation],
}

/// One execution-leg inconsistency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExecutionIssue {
    pub field: String,
    pub expected: String,
    pub actual: String,
}

impl ExecutionIssue {
    #[must_use]
    pub fn message(&self) -> String {
        format!(
            "execution field {}: expected {}, actual {}",
            self.field, self.expected, self.actual
        )
    }
}

/// The execution-leg report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExecutionConsistencyReport {
    pub request_id: String,
    pub status: &'static str,
    pub issues: Vec<ExecutionIssue>,
}

impl ExecutionConsistencyReport {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }
}

fn push(issues: &mut Vec<ExecutionIssue>, field: &str, expected: &str, actual: &str) {
    issues.push(ExecutionIssue {
        field: field.to_owned(),
        expected: expected.to_owned(),
        actual: actual.to_owned(),
    });
}

/// The terminal envelope's final result-tree digest, from
/// `outcome.measures` (`result-tree.v1=<digest>`).
#[must_use]
pub fn terminal_result_tree(envelope: &EvidenceEnvelopeV2) -> Option<String> {
    envelope
        .outcome
        .measures
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find_map(|measure| {
            measure
                .strip_prefix(RESULT_TREE_MEASURE_KEY)
                .and_then(|rest| rest.strip_prefix('='))
                .map(str::to_owned)
        })
}

/// Checks one completed execution request's result-tree bindings.
#[must_use]
pub fn check_execution(observation: &ExecutionObservation<'_>) -> ExecutionConsistencyReport {
    let envelope = observation.envelope;
    let mut issues = Vec::new();

    if envelope.request_type != EvidenceRequestTypeV1::Execute {
        push(
            &mut issues,
            "request_type",
            "execute",
            envelope.request_type.as_str(),
        );
    }

    let evidence_tree = terminal_result_tree(envelope);
    let passing_test = envelope
        .stages
        .iter()
        .any(|stage| stage.name.as_str() == "test" && stage.verdict == StageVerdict::Pass);

    match (&observation.claimed_result_tree, &evidence_tree) {
        (Some(claimed), Some(evidenced)) => {
            if claimed != evidenced {
                push(
                    &mut issues,
                    "result-tree digest",
                    &format!("claim {RESULT_TREE_CLAIM_KEY} == terminal measure {evidenced}"),
                    claimed,
                );
            }
        }
        (Some(claimed), None) => push(
            &mut issues,
            "terminal measure",
            &format!("{RESULT_TREE_MEASURE_KEY}={claimed}"),
            "missing",
        ),
        (None, Some(evidenced)) => push(
            &mut issues,
            "result-tree claim",
            &format!("{RESULT_TREE_CLAIM_KEY} = {evidenced}"),
            "missing",
        ),
        (None, None) => {}
    }

    // A claimed/evidenced final digest requires a passing test stage: the
    // digest must never precede verification (digest-after-verify).
    if (observation.claimed_result_tree.is_some() || evidence_tree.is_some()) && !passing_test {
        push(
            &mut issues,
            "passing test stage",
            "present before any final result-tree digest",
            "missing",
        );
    }

    // A converged acceptance requires the final digest everywhere.
    if envelope.outcome.status == OutcomeStatus::Accepted {
        if evidence_tree.is_none() {
            push(
                &mut issues,
                "terminal measure",
                &format!("{RESULT_TREE_MEASURE_KEY}=<digest> on accepted outcome"),
                "missing",
            );
        }
        if observation.claimed_result_tree.is_none() {
            push(
                &mut issues,
                "result-tree claim",
                &format!("{RESULT_TREE_CLAIM_KEY} on accepted outcome"),
                "missing",
            );
        }
    }

    // The claimed bytes must exist: a digest that does not resolve through
    // a verifying CAS read identifies nothing.
    if let (Some(claimed), Some(false)) = (
        &observation.claimed_result_tree,
        observation.claimed_tree_resolves,
    ) {
        push(
            &mut issues,
            "result-tree artifact",
            &format!("CAS bytes for {claimed}"),
            "unresolvable",
        );
    }

    // The evidenced digest must appear on the passing test stage's
    // artifact list (E-01: recorded three ways).
    if let Some(evidenced) = &evidence_tree {
        let on_test_stage = envelope.stages.iter().any(|stage| {
            stage.name.as_str() == "test"
                && stage.verdict == StageVerdict::Pass
                && stage
                    .artifacts
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .any(|artifact| artifact == evidenced)
        });
        if passing_test && !on_test_stage {
            push(
                &mut issues,
                "test stage artifacts",
                &format!("contains {evidenced}"),
                "missing",
            );
        }
    }

    // Post-finalization mutations: every changed tree digest requires a
    // valid, correctly linked lineage document.
    let mut predecessor = observation.claimed_result_tree.clone().or(evidence_tree);
    for mutation in observation.mutations {
        let Some(previous) = predecessor.clone() else {
            push(
                &mut issues,
                "result-tree mutation",
                "a finalized predecessor digest",
                &mutation.digest,
            );
            break;
        };
        if mutation.digest == previous {
            predecessor = Some(previous);
            continue;
        }
        match &mutation.lineage {
            None => push(
                &mut issues,
                "lineage document",
                &format!("CAS lineage for {previous} -> {}", mutation.digest),
                "missing",
            ),
            Some(bytes) => match serde_json::from_slice::<LineageDocument>(bytes) {
                Err(error) => push(
                    &mut issues,
                    "lineage document",
                    "valid lineage JSON (predecessor_digest, successor_digest, reason)",
                    &format!("malformed: {error}"),
                ),
                Ok(document) => {
                    if document.predecessor_digest != previous
                        || document.successor_digest != mutation.digest
                        || document.reason.trim().is_empty()
                    {
                        push(
                            &mut issues,
                            "lineage linkage",
                            &format!("{previous} -> {}", mutation.digest),
                            &format!(
                                "{} -> {} (reason {:?})",
                                document.predecessor_digest,
                                document.successor_digest,
                                document.reason
                            ),
                        );
                    }
                }
            },
        }
        predecessor = Some(mutation.digest.clone());
    }

    ExecutionConsistencyReport {
        request_id: envelope.request_id.to_string(),
        status: if issues.is_empty() { "pass" } else { "fail" },
        issues,
    }
}

/// Checks the review-budget grant grammar (SALSA-3-45, gap #88) over one
/// request's evidence chain, oldest record first.
///
/// A granted resume must chain verifiably. The grammar is deliberately
/// narrow, so an unreadable or un-cited grant is a check failure rather
/// than a silent extension of a verification stage's budget:
///
/// - Every record carrying a `granted-review-budget:` measure must carry
///   EXACTLY the ratified fixed label ([`REVIEW_BUDGET_EXTENSION_LABEL`]).
///   The factor is not operator-chosen, so any other value is evidence
///   that did not come from this factory's grant path.
/// - Every such record must also carry a `resume-basis: HumanVerdict
///   <digest>` measure naming the accepted disposition that authorized
///   it. A grant without its citing disposition is unattributable.
/// - At most one disposition may be cited by grant-carrying records
///   across the whole chain: the grant is capped at one per request, and
///   a second citing disposition means a second grant was armed.
///
/// Pure over the measures already read from the chain; the caller owns
/// every read.
#[must_use]
pub fn review_budget_grant_issues(chain: &[EvidenceEnvelopeV2]) -> Vec<ExecutionIssue> {
    /// The grant measure's prefix, mirroring the `granted-review-loops`
    /// grammar. Duplicated from the orchestration crate on purpose: this
    /// crate is plain data and depends only on `contracts`, so the check
    /// reads the wire grammar rather than the producer's constants.
    const GRANTED_REVIEW_BUDGET_PREFIX: &str = "granted-review-budget: ";
    /// The only ratified extension label (fixed, non-configurable in v1).
    const REVIEW_BUDGET_EXTENSION_LABEL: &str = "1.5x";
    /// The resume-basis measure naming the authorizing disposition.
    const RESUME_BASIS_PREFIX: &str = "resume-basis: HumanVerdict ";

    let mut issues = Vec::new();
    let mut cited: Vec<String> = Vec::new();
    for envelope in chain {
        let measures = envelope.outcome.measures.as_deref().unwrap_or_default();
        let Some(label) = measures
            .iter()
            .find_map(|measure| measure.strip_prefix(GRANTED_REVIEW_BUDGET_PREFIX))
        else {
            continue;
        };
        if label != REVIEW_BUDGET_EXTENSION_LABEL {
            push(
                &mut issues,
                "review-budget grant factor",
                REVIEW_BUDGET_EXTENSION_LABEL,
                label,
            );
        }
        match measures
            .iter()
            .find_map(|measure| measure.strip_prefix(RESUME_BASIS_PREFIX))
        {
            Some(disposition) => {
                if !cited.iter().any(|seen| seen == disposition) {
                    cited.push(disposition.to_owned());
                }
            }
            None => push(
                &mut issues,
                "review-budget grant basis",
                "a resume-basis measure citing the accepted disposition",
                "absent",
            ),
        }
    }
    if cited.len() > 1 {
        push(
            &mut issues,
            "review-budget grant count",
            "at most one cited disposition per request",
            &cited.join(", "),
        );
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone as _, Utc};
    use contracts::{ModelInvocation, RiskTier, StageVerdict};
    use orchestration::execution::machine::{
        CompletedStageRecord, EnvelopeIdentity, ExecStage, NamedDigest, TerminalOutcome,
        build_terminal_envelope,
    };
    use uuid::Uuid;

    fn digest(byte: u8) -> String {
        format!("sha256:{}", format!("{byte:02x}").repeat(32))
    }

    fn invocation() -> ModelInvocation {
        ModelInvocation {
            provider: "fake-provider".to_owned(),
            model: "fake-model".to_owned(),
            input_tokens: 10,
            cached_input_tokens: None,
            output_tokens: 5,
            cost_usd: Some(0.01),
            accounting: contracts::Accounting::GatewayMetered,
            imputation_method: None,
        }
    }

    fn stage(
        stage: ExecStage,
        verdict: StageVerdict,
        artifacts: &[(&str, u8)],
    ) -> CompletedStageRecord {
        CompletedStageRecord {
            stage,
            stage_id: Uuid::now_v7(),
            attempt: 1,
            verdict,
            started_at: Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
            ended_at: Utc.timestamp_opt(1_700_000_060, 0).unwrap(),
            inputs: vec![NamedDigest::new("ticket.v1", &digest(0x01))],
            artifacts: artifacts
                .iter()
                .map(|(name, byte)| NamedDigest::new(name, &digest(*byte)))
                .collect(),
            invocations: if stage == ExecStage::Test {
                Vec::new()
            } else {
                vec![invocation()]
            },
            performer: (stage != ExecStage::Test).then(|| "fake-model".to_owned()),
            measures: vec![],
        }
    }

    fn identity() -> EnvelopeIdentity {
        EnvelopeIdentity {
            request_id: Uuid::now_v7(),
            planning_request_id: Uuid::now_v7(),
            workflow_version: "execution-workflow.v1".to_owned(),
            policy_version: "policy.v1".to_owned(),
            target_refs: vec![format!("mario-guerra/mambo@{}", "a".repeat(40))],
            risk_tier: RiskTier::T2,
            budget_usd: 15.0,
            binding_measures: vec![
                format!("admission.decomposition_digest={}", digest(0x02)),
                "admission.ticket_index=0".to_owned(),
                format!("admission.ticket_digest={}", digest(0x03)),
            ],
            consumption: None,
        }
    }

    fn converged_envelope(tree: u8) -> contracts::EvidenceEnvelopeV2 {
        let stages = [
            stage(ExecStage::Code, StageVerdict::Report, &[("patch.v1", 0x10)]),
            stage(
                ExecStage::Review,
                StageVerdict::Go,
                &[("review.v1", 0x11), ("review-findings.v1", 0x12)],
            ),
            stage(
                ExecStage::Test,
                StageVerdict::Pass,
                &[("test-report.v2", 0x13), ("result-tree.v1", tree)],
            ),
        ];
        build_terminal_envelope(
            &identity(),
            &stages,
            &TerminalOutcome::Converged {
                result_tree_digest: digest(tree),
            },
        )
    }

    #[test]
    fn matching_claim_measure_artifact_and_resolvable_cas_pass() {
        let envelope = converged_envelope(0x14);
        let report = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x14)),
            claimed_tree_resolves: Some(true),
            mutations: &[],
        });
        assert!(report.is_clean(), "unexpected issues: {:?}", report.issues);
        assert_eq!(report.status, "pass");
    }

    #[test]
    fn unresolvable_cas_artifact_fails() {
        let envelope = converged_envelope(0x14);
        let report = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x14)),
            claimed_tree_resolves: Some(false),
            mutations: &[],
        });
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.field == "result-tree artifact")
        );
    }

    #[test]
    fn claim_evidence_digest_mismatch_fails() {
        let envelope = converged_envelope(0x14);
        let report = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x99)),
            claimed_tree_resolves: Some(true),
            mutations: &[],
        });
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.field == "result-tree digest")
        );
    }

    #[test]
    fn claim_without_passing_test_stage_fails() {
        // An escalated run (no test PASS) must never carry a final digest.
        let stages = [stage(
            ExecStage::Code,
            StageVerdict::Report,
            &[("patch.v1", 0x10)],
        )];
        let envelope = build_terminal_envelope(
            &identity(),
            &stages,
            &TerminalOutcome::Escalated {
                gate: "review".to_owned(),
                iterations: 3,
                defects: vec!["review-hold-exhaustion: 3 holds".to_owned()],
            },
        );
        let report = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x14)),
            claimed_tree_resolves: Some(true),
            mutations: &[],
        });
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.field == "passing test stage")
        );
    }

    #[test]
    fn accepted_outcome_missing_claim_fails() {
        let envelope = converged_envelope(0x14);
        let report = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: None,
            claimed_tree_resolves: None,
            mutations: &[],
        });
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.field == "result-tree claim")
        );
    }

    #[test]
    fn changed_tree_without_lineage_fails() {
        let envelope = converged_envelope(0x14);
        let report = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x14)),
            claimed_tree_resolves: Some(true),
            mutations: &[ResultTreeMutation {
                digest: digest(0x20),
                lineage: None,
            }],
        });
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.field == "lineage document" && issue.actual == "missing")
        );
    }

    #[test]
    fn malformed_and_disconnected_lineage_fail() {
        let envelope = converged_envelope(0x14);
        let malformed = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x14)),
            claimed_tree_resolves: Some(true),
            mutations: &[ResultTreeMutation {
                digest: digest(0x20),
                lineage: Some(b"not json".to_vec()),
            }],
        });
        assert!(malformed.issues.iter().any(
            |issue| issue.field == "lineage document" && issue.actual.starts_with("malformed")
        ));

        let disconnected_doc = serde_json::to_vec(&LineageDocument {
            predecessor_digest: digest(0x77),
            successor_digest: digest(0x20),
            reason: "r".to_owned(),
        })
        .unwrap();
        let disconnected = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x14)),
            claimed_tree_resolves: Some(true),
            mutations: &[ResultTreeMutation {
                digest: digest(0x20),
                lineage: Some(disconnected_doc),
            }],
        });
        assert!(
            disconnected
                .issues
                .iter()
                .any(|issue| issue.field == "lineage linkage")
        );
    }

    #[test]
    fn valid_lineage_chain_passes() {
        let envelope = converged_envelope(0x14);
        let lineage = serde_json::to_vec(&LineageDocument {
            predecessor_digest: digest(0x14),
            successor_digest: digest(0x20),
            reason: "post-finalization remediation".to_owned(),
        })
        .unwrap();
        let report = check_execution(&ExecutionObservation {
            envelope: &envelope,
            claimed_result_tree: Some(digest(0x14)),
            claimed_tree_resolves: Some(true),
            mutations: &[ResultTreeMutation {
                digest: digest(0x20),
                lineage: Some(lineage),
            }],
        });
        assert!(report.is_clean(), "unexpected issues: {:?}", report.issues);
    }

    /// SALSA-3-45 AC5: a chain carrying the new measure with its citing
    /// disposition is clean, and the grammar reads the real producer's
    /// bytes — the measure strings come from the orchestration crate.
    #[test]
    fn review_budget_grant_with_its_citing_disposition_passes() {
        let mut granted = converged_envelope(0x14);
        granted.outcome.measures = Some(vec![
            orchestration::execution::resume::resume_basis_measure(&digest(0x30)),
            orchestration::execution::resume::granted_review_budget_measure(),
        ]);
        let plain = converged_envelope(0x15);
        let issues = review_budget_grant_issues(&[plain, granted]);
        assert!(issues.is_empty(), "unexpected issues: {issues:?}");
    }

    /// AC5: a grant whose record does not cite the accepted disposition
    /// is unattributable and fails.
    #[test]
    fn review_budget_grant_without_a_resume_basis_fails() {
        let mut granted = converged_envelope(0x14);
        granted.outcome.measures = Some(vec![
            orchestration::execution::resume::granted_review_budget_measure(),
        ]);
        let issues = review_budget_grant_issues(&[granted]);
        assert_eq!(issues.len(), 1, "unexpected issues: {issues:?}");
        assert_eq!(issues[0].field, "review-budget grant basis");
        assert_eq!(issues[0].actual, "absent");
    }

    /// AC5: the extension factor is fixed; a record claiming any other
    /// label did not come from this factory's grant path.
    #[test]
    fn review_budget_grant_with_a_foreign_factor_fails() {
        let mut granted = converged_envelope(0x14);
        granted.outcome.measures = Some(vec![
            orchestration::execution::resume::resume_basis_measure(&digest(0x30)),
            "granted-review-budget: 4x".to_owned(),
        ]);
        let issues = review_budget_grant_issues(&[granted]);
        assert_eq!(issues.len(), 1, "unexpected issues: {issues:?}");
        assert_eq!(issues[0].field, "review-budget grant factor");
        assert_eq!(issues[0].expected, "1.5x");
        assert_eq!(issues[0].actual, "4x");
    }

    /// AC4: the grant is capped at one per request, so grant-carrying
    /// records citing two different dispositions are a check failure.
    #[test]
    fn two_cited_dispositions_exceed_the_one_grant_cap() {
        let measure = orchestration::execution::resume::granted_review_budget_measure();
        let mut first = converged_envelope(0x14);
        first.outcome.measures = Some(vec![
            orchestration::execution::resume::resume_basis_measure(&digest(0x30)),
            measure.clone(),
        ]);
        let mut second = converged_envelope(0x15);
        second.outcome.measures = Some(vec![
            orchestration::execution::resume::resume_basis_measure(&digest(0x31)),
            measure,
        ]);
        let issues = review_budget_grant_issues(&[first, second]);
        assert_eq!(issues.len(), 1, "unexpected issues: {issues:?}");
        assert_eq!(issues[0].field, "review-budget grant count");
    }

    /// A chain with no grant at all has nothing to say.
    #[test]
    fn a_chain_without_any_grant_is_clean() {
        let issues = review_budget_grant_issues(&[converged_envelope(0x14)]);
        assert!(issues.is_empty(), "unexpected issues: {issues:?}");
    }
}
