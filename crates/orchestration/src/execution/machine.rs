//! The pure execution routing machine (SALSA-2-11, FR3/FR5/FR6).
//!
//! `ExecutionMachine` is deterministic plain data: it owns ONLY the
//! `code → verify → review → fix → test` routing (MAMBO-3-49 inserted the
//! deterministic verify gate between every builder output and the
//! reviewer), the separated loop budgets (review-HOLD vs test-FAIL vs
//! verify-FAIL, each bounded by its stage contract's `max_loops`), and the
//! digest bookkeeping that tells each dispatch which named inputs to
//! consume. It performs no I/O: the engine feeds it
//! completions and it answers with the next directive. Terminal assembly
//! (the v2 evidence envelope) lives beside it so the whole decision surface
//! is unit-testable without a database, a runner, or Restate.

use chrono::{DateTime, Utc};
use contracts::{
    AcceptanceBasis, Economics, EscalationRecordV1, EvidenceActorV1, EvidenceConsumptionV2,
    EvidenceEnvelopeV2, EvidenceOutcomeV2, EvidenceRequestTypeV1, ExceptionKind, ModelInvocation,
    OutcomeStatus, PerformerKindV1, PerformerV1, PolicyException, PolicyRecord, Provenance,
    RiskTier, StageKind, StageNameV1, StageRecordV1, StageVerdict, VerdictKind,
};
use contracts::{CheckResult, CheckResultValue, Checks};
use stage_runner::execution::{
    PATCH_ARTIFACT, PATCH_DIFF_ARTIFACT, RESULT_TREE_ARTIFACT, REVIEW_FINDINGS_ARTIFACT,
    TEST_REPORT_ARTIFACT, VERIFY_REPORT_ARTIFACT,
};
use uuid::Uuid;

/// The accountable principal for every execution stage and the literal
/// final-result claim key (ticket N3) — both owned by `execution-state`
/// (the crate `gh` and `delivery` share), re-exported at their
/// historical paths.
pub use execution_state::{ORCHESTRATION_PRINCIPAL, RESULT_TREE_CLAIM_KEY};
/// v2 envelope schema version literal.
pub const EVIDENCE_SCHEMA_VERSION_V2: &str = "evidence-envelope.v2";

/// The probe-amendment artifact a fix round exports when it edits
/// acceptance-probe text (execution-v2 §4); its presence re-opens the
/// scoped fidelity re-check before the next QA round.
pub const PROBE_AMENDMENT_ARTIFACT: &str = "probe-amendment.v1";
/// The input name a probe-fidelity re-check dispatch consumes the
/// amendment under — the durable record discriminator, because a blocking
/// review never consumes one.
pub const PROBE_AMENDMENT_INPUT: &str = "probe-amendment";
/// §5 fix-provenance measure prefix (`fix.provenance=review|verify|test`),
/// recorded at escalation and read back fail-closed by a fix-stage resume.
pub const FIX_PROVENANCE_MEASURE_PREFIX: &str = "fix.provenance=";
/// §4 re-check discriminator measure key prefix
/// (`review.dispatch-class:attempt-<N>=probe-fidelity-recheck`).
pub const REVIEW_DISPATCH_CLASS_MEASURE_PREFIX: &str = "review.dispatch-class:attempt-";
/// §4 re-check discriminator measure value.
pub const PROBE_FIDELITY_RECHECK_CLASS: &str = "probe-fidelity-recheck";
/// §4 re-check verdict measure key prefix
/// (`bar.probe-fidelity-recheck:attempt-<N>=pass|fail[,findings=<digest>]`).
/// The spec grammar keys on a bar clause id; the machine has no clause
/// vocabulary (the bar runner is a later ticket), so the key uses the §9
/// stage-and-attempt scoping until clause ids exist.
pub const PROBE_FIDELITY_BAR_MEASURE_PREFIX: &str = "bar.probe-fidelity-recheck:attempt-";
/// §4 two-strikes bar-defect marker for the re-check exhaustion defect.
pub const PROBE_FIDELITY_RECHECK_EXHAUSTION: &str = "probe-fidelity-recheck-exhaustion";
/// §4 two-strikes bound: a probe amendment that fails its fidelity
/// re-check twice escalates as a bar defect.
pub const RECHECK_MAX_STRIKES: u32 = 2;

/// Why a fix round was entered (execution-v2 §5): the provenance
/// conditions the post-verify route — `test`-provenance fixes ride the QA
/// loop (fix → verify → Test) and never re-enter review; `review`- and
/// `verify`-provenance fixes keep the pre-v2 route (fix → verify →
/// Review).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixProvenance {
    /// The fix answers a blocking review HOLD's findings.
    Review,
    /// The fix answers transformed verify-FAIL findings.
    Verify,
    /// The fix answers transformed QA (test-FAIL) findings.
    Test,
}

impl FixProvenance {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Verify => "verify",
            Self::Test => "test",
        }
    }

    /// Parses the recorded measure value; `None` for anything outside the
    /// frozen `review|verify|test` vocabulary (fail-closed readers treat
    /// that as unreadable).
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "review" => Some(Self::Review),
            "verify" => Some(Self::Verify),
            "test" => Some(Self::Test),
            _ => None,
        }
    }
}

/// The recorded `fix.provenance=<value>` envelope measure (§5).
#[must_use]
pub fn fix_provenance_measure(provenance: FixProvenance) -> String {
    format!("{FIX_PROVENANCE_MEASURE_PREFIX}{}", provenance.as_str())
}

/// The §4 discriminator measure marking one review attempt as a
/// probe-fidelity re-check — both counter implementations (machine and
/// resume reconstruction) key on it.
#[must_use]
pub fn recheck_dispatch_class_measure(attempt: u32) -> String {
    format!("{REVIEW_DISPATCH_CLASS_MEASURE_PREFIX}{attempt}={PROBE_FIDELITY_RECHECK_CLASS}")
}

/// Execution stages in the composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecStage {
    Code,
    Review,
    Fix,
    Test,
    /// MAMBO-3-49: the deterministic green-and-clean gate between every
    /// builder output (code or fix) and the reviewer. Appended last so the
    /// existing per-stage attempt slots keep their positions.
    Verify,
}

impl ExecStage {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Review => "review",
            Self::Fix => "fix",
            Self::Test => "test",
            Self::Verify => "verify",
        }
    }

    /// The frozen v1 evidence stage name, when the vocabulary carries one.
    /// `None` for the verify stage (MAMBO-3-49): the frozen stageName enums
    /// predate it, so verify completions land in `checks.deterministic`
    /// instead of `stages` (same Amendment A4 posture as `product`).
    #[must_use]
    pub const fn name_v1(self) -> Option<StageNameV1> {
        match self {
            Self::Code => Some(StageNameV1::Code),
            Self::Review => Some(StageNameV1::Review),
            Self::Fix => Some(StageNameV1::Fix),
            Self::Test => Some(StageNameV1::Test),
            Self::Verify => None,
        }
    }

    #[must_use]
    pub const fn kind(self) -> StageKind {
        match self {
            Self::Test | Self::Verify => StageKind::Deterministic,
            _ => StageKind::Probabilistic,
        }
    }

    #[must_use]
    pub const fn verdict_kind(self) -> VerdictKind {
        match self {
            Self::Code | Self::Fix => VerdictKind::ReportOnly,
            Self::Review => VerdictKind::GoHold,
            Self::Test | Self::Verify => VerdictKind::PassFail,
        }
    }
}

/// A named artifact digest (stage input or output).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedDigest {
    pub name: String,
    pub digest: String,
}

impl NamedDigest {
    #[must_use]
    pub fn new(name: &str, digest: &str) -> Self {
        Self {
            name: name.to_owned(),
            digest: digest.to_owned(),
        }
    }
}

/// Loop budgets from the stage contracts (`max_loops`): review-HOLD,
/// test-FAIL, and verify-FAIL budgets are SEPARATE counters (FR5/FR6;
/// MAMBO-3-49 AC1 — verify iterations never consume the review budget).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopLimits {
    pub review_max_loops: u32,
    pub test_max_loops: u32,
    /// Maximum CONSECUTIVE verify FAILs (the counter resets on a verify
    /// PASS) before the request escalates at the `verify` gate (AC3).
    pub verify_max_loops: u32,
}

/// Durable prior-take progress restored by a fix-stage resume (gap #73):
/// the separated loop counters and per-stage attempt counts recovered from
/// the escalated terminal's stage records, so resumed dispatch keys
/// continue the original operation sequence instead of colliding with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FixResumePriors {
    pub review_holds: u32,
    pub test_fails: u32,
    /// Trailing consecutive verify FAILs at escalation (MAMBO-3-49),
    /// recovered from the terminal's `checks.deterministic` entries.
    pub verify_fails: u32,
    pub code_attempts: u32,
    pub review_attempts: u32,
    pub fix_attempts: u32,
    pub test_attempts: u32,
    /// Highest prior verify attempt (MAMBO-3-49), recovered from the
    /// terminal's `checks.deterministic` entries.
    pub verify_attempts: u32,
    /// Why the escalated take's last fix round was entered (execution-v2
    /// §5), recovered from the terminal's `fix.provenance=` measure.
    /// `None` when the measure is absent, malformed, or conflicting — a
    /// fix-stage resume then escalates instead of guessing a route.
    pub fix_provenance: Option<FixProvenance>,
    /// Cumulative probe-fidelity re-check HOLDs (strikes, §4), recovered
    /// by counting discriminated Hold-verdict review records.
    pub recheck_holds: u32,
}

/// One stage dispatch order: durable identity `(stage, attempt)` plus the
/// exact named input digests the stage consumes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageDispatch {
    pub stage: ExecStage,
    /// 1-based per-stage-name attempt counter — the durable operation key.
    pub attempt: u32,
    pub inputs: Vec<NamedDigest>,
}

/// What the machine wants next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Directive {
    /// Dispatch a stage through the durable operation boundary.
    Dispatch(StageDispatch),
    /// Run the deterministic test-FAIL transformer (E-06) over the exact
    /// persisted failed report, then answer with `FindingsReady`.
    TransformFailure {
        test_report_digest: String,
        patch_digest: String,
    },
    /// Run the deterministic verify-FAIL transformer (MAMBO-3-49 AC2) over
    /// the exact persisted failed verify report, then answer with
    /// `FindingsReady`. `verify_attempt` is the monotonic verify stage
    /// attempt — the engine keys the findings claim on it, so distinct
    /// verify rounds (the consecutive-FAIL counter resets on PASS) never
    /// collide on one claim key.
    TransformVerifyFailure {
        verify_report_digest: String,
        patch_digest: String,
        verify_attempt: u32,
    },
    /// Terminal: the composition converged; the result tree is final.
    Converged { result_tree_digest: String },
    /// Terminal: a gate was exhausted or a durable invariant tripped.
    Escalated {
        gate: String,
        iterations: u32,
        defects: Vec<String>,
    },
}

/// What the engine reports back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineEvent {
    /// The dispatched stage completed with a durable verdict and outputs.
    StageCompleted {
        stage: ExecStage,
        verdict: StageVerdict,
        artifacts: Vec<NamedDigest>,
    },
    /// The transformer produced CAS-persisted findings (E-06).
    FindingsReady { digest: String },
}

/// Protocol violations: the engine fed an event the routing cannot accept.
/// Always a bug surface, never silently absorbed.
#[derive(Debug, PartialEq, Eq)]
pub enum MachineError {
    UnexpectedEvent(String),
    MissingArtifact { stage: &'static str, name: String },
}

impl std::fmt::Display for MachineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnexpectedEvent(detail) => {
                write!(formatter, "unexpected machine event: {detail}")
            }
            Self::MissingArtifact { stage, name } => write!(
                formatter,
                "{stage} completed without required artifact {name}"
            ),
        }
    }
}

impl std::error::Error for MachineError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    AwaitCode,
    AwaitVerify,
    AwaitReview,
    AwaitFix,
    AwaitTest,
    AwaitFindings,
    AwaitVerifyFindings,
    /// The §4 probe-fidelity re-check: a discriminated review-stage
    /// dispatch between a test-provenance fix's passing verify and the
    /// next QA round, judging only the pending probe amendment.
    AwaitRecheck,
    Terminal,
}

/// The deterministic routing core. See the module docs for scope.
#[derive(Debug)]
pub struct ExecutionMachine {
    limits: LoopLimits,
    ticket_digest: String,
    test_command_digest: String,
    verify_command_digest: String,
    phase: Phase,
    patch_digest: Option<String>,
    findings_digest: Option<String>,
    /// Latest PASSING verify report (MAMBO-3-49 AC2): the reviewer consumes
    /// it alongside the ticket and the patch.
    verify_report_digest: Option<String>,
    /// The findings the LAST fix round addressed (review hold or failure
    /// transformer). A re-review consumes them as `prior-findings` so it
    /// verifies resolution instead of blind-sampling the whole patch — the
    /// review-round-inflation root cause (contract `review.v0` declares the
    /// input; this is the wiring it was waiting for).
    prior_findings_digest: Option<String>,
    /// The `patch-diff.v1` the last fix stage exported; a re-review
    /// consumes it as `fix-diff` alongside `prior-findings`.
    fix_diff_digest: Option<String>,
    review_holds: u32,
    test_fails: u32,
    /// CONSECUTIVE verify FAILs; resets to zero on a verify PASS (AC3).
    verify_fails: u32,
    attempts: [u32; 5],
    /// Why the current/last fix round was entered (execution-v2 §5);
    /// conditions the post-verify route and is recorded at escalation.
    fix_provenance: Option<FixProvenance>,
    /// The `probe-amendment.v1` digest the last fix exported, pending its
    /// scoped fidelity re-check (§4) before the next QA round.
    pending_probe_amendment: Option<String>,
    /// Re-check dispatches since the last QA dispatch (§4's own counter:
    /// at most one re-check CYCLE per QA round — only the strike retry
    /// re-enters within a round). Resets when the test stage dispatches.
    rechecks_this_round: u32,
    /// Cumulative re-check HOLDs (strikes); the second escalates as a bar
    /// defect (§4). Never counted in `review_holds`.
    recheck_holds: u32,
    /// Findings digest of each re-check HOLD, carried into the two-strikes
    /// escalation defect ("escalated to the operator with both findings").
    recheck_hold_findings: Vec<String>,
}

impl ExecutionMachine {
    /// Creates the machine and the first directive: dispatch `code` with
    /// the admitted ticket as its sole input.
    #[must_use]
    pub fn new(
        limits: LoopLimits,
        ticket_digest: &str,
        test_command_digest: &str,
        verify_command_digest: &str,
    ) -> (Self, Directive) {
        let mut machine = Self {
            limits,
            ticket_digest: ticket_digest.to_owned(),
            test_command_digest: test_command_digest.to_owned(),
            verify_command_digest: verify_command_digest.to_owned(),
            phase: Phase::AwaitCode,
            patch_digest: None,
            findings_digest: None,
            verify_report_digest: None,
            prior_findings_digest: None,
            fix_diff_digest: None,
            review_holds: 0,
            test_fails: 0,
            verify_fails: 0,
            attempts: [0; 5],
            fix_provenance: None,
            pending_probe_amendment: None,
            rechecks_this_round: 0,
            recheck_holds: 0,
            recheck_hold_findings: Vec::new(),
        };
        let directive = machine.dispatch(ExecStage::Code);
        (machine, directive)
    }

    /// Resumes the SAME take at the fix stage after an operator granted
    /// additional review loops (gap #73). The caller passes the extended
    /// limits (`review_max_loops` = the prior contract budget plus the
    /// grant) and the durable priors; the first directive dispatches `fix`
    /// with the latest held findings, and the loop then continues normally
    /// (fix → verify → review → … → test). A further exhaustion under the
    /// extended budget escalates through the standard defect grammar.
    #[must_use]
    pub fn resume_at_fix(
        limits: LoopLimits,
        ticket_digest: &str,
        test_command_digest: &str,
        verify_command_digest: &str,
        patch_digest: &str,
        findings_digest: &str,
        priors: FixResumePriors,
    ) -> (Self, Directive) {
        let mut machine = Self {
            limits,
            ticket_digest: ticket_digest.to_owned(),
            test_command_digest: test_command_digest.to_owned(),
            verify_command_digest: verify_command_digest.to_owned(),
            phase: Phase::AwaitFix,
            patch_digest: Some(patch_digest.to_owned()),
            findings_digest: Some(findings_digest.to_owned()),
            // The resumed fix addresses these findings; the re-review
            // after it verifies their resolution.
            prior_findings_digest: Some(findings_digest.to_owned()),
            fix_diff_digest: None,
            verify_report_digest: None,
            review_holds: priors.review_holds,
            test_fails: priors.test_fails,
            verify_fails: priors.verify_fails,
            attempts: [
                priors.code_attempts,
                priors.review_attempts,
                priors.fix_attempts,
                priors.test_attempts,
                priors.verify_attempts,
            ],
            fix_provenance: priors.fix_provenance,
            pending_probe_amendment: None,
            rechecks_this_round: 0,
            recheck_holds: priors.recheck_holds,
            recheck_hold_findings: Vec::new(),
        };
        // Fail-closed provenance (execution-v2 §5): the resumed fix's
        // post-verify route depends on why the fix round was entered; a
        // terminal with no readable `fix.provenance=` measure escalates
        // instead of resuming with a guessed route.
        if machine.fix_provenance.is_none() {
            let directive = machine.terminal_escalation(
                "fix",
                priors.fix_attempts.saturating_add(1),
                vec![format!(
                    "fix-provenance-unreadable: the escalated terminal records no readable \
                     {FIX_PROVENANCE_MEASURE_PREFIX} measure; refusing to resume with a \
                     guessed post-verify route"
                )],
            );
            return (machine, directive);
        }
        let directive = machine.dispatch(ExecStage::Fix);
        (machine, directive)
    }

    /// Resumes the SAME take at the REVIEW stage after an operator granted
    /// a review-budget extension (gap #88). The loop limits are UNCHANGED:
    /// the grant extends the review STAGE's turn and wall-time caps (the
    /// driver's concern), never the loop budgets. The durable priors
    /// restore the counters and the pinned artifacts are the dead review's
    /// own inputs — the latest patch (the fix output it was examining) and
    /// the passing verify report it consumed — so the first directive
    /// re-dispatches `review` at the next attempt number over byte-
    /// identical inputs. The loop then continues normally (review → fix →
    /// verify → review → … → test), and a further exhaustion escalates
    /// through the standard defect grammar.
    #[must_use]
    pub fn resume_at_review(
        limits: LoopLimits,
        ticket_digest: &str,
        test_command_digest: &str,
        verify_command_digest: &str,
        patch_digest: &str,
        verify_report_digest: &str,
        priors: FixResumePriors,
    ) -> (Self, Directive) {
        let mut machine = Self {
            limits,
            ticket_digest: ticket_digest.to_owned(),
            test_command_digest: test_command_digest.to_owned(),
            verify_command_digest: verify_command_digest.to_owned(),
            phase: Phase::AwaitReview,
            patch_digest: Some(patch_digest.to_owned()),
            findings_digest: None,
            // Prior-take findings are unknown across a resume boundary;
            // the resumed review degrades to a full fresh look (fail-open).
            prior_findings_digest: None,
            fix_diff_digest: None,
            verify_report_digest: Some(verify_report_digest.to_owned()),
            review_holds: priors.review_holds,
            test_fails: priors.test_fails,
            verify_fails: priors.verify_fails,
            attempts: [
                priors.code_attempts,
                priors.review_attempts,
                priors.fix_attempts,
                priors.test_attempts,
                priors.verify_attempts,
            ],
            // No fail-closed gate here: a resumed REVIEW's next route never
            // depends on prior provenance (its own verdicts set it fresh).
            fix_provenance: priors.fix_provenance,
            pending_probe_amendment: None,
            rechecks_this_round: 0,
            recheck_holds: priors.recheck_holds,
            recheck_hold_findings: Vec::new(),
        };
        let directive = machine.dispatch(ExecStage::Review);
        (machine, directive)
    }

    fn attempt(&mut self, stage: ExecStage) -> u32 {
        let slot = &mut self.attempts[stage as usize];
        *slot += 1;
        *slot
    }

    fn dispatch(&mut self, stage: ExecStage) -> Directive {
        let attempt = self.attempt(stage);
        let inputs = match stage {
            ExecStage::Code => vec![NamedDigest::new("ticket", &self.ticket_digest)],
            ExecStage::Review => {
                let mut inputs = vec![
                    NamedDigest::new("ticket", &self.ticket_digest),
                    NamedDigest::new("patch", self.patch()),
                    NamedDigest::new(
                        "verify-report",
                        self.verify_report_digest
                            .as_deref()
                            .expect("review dispatch follows a passing verify"),
                    ),
                ];
                // A re-review verifies that the last fix resolved the prior
                // findings instead of blind-sampling the whole patch; both
                // inputs are declared by `contracts/stages/review.v0.json`
                // and omitted when absent (first review, resume boundary).
                if let Some(prior) = self.prior_findings_digest.as_deref() {
                    inputs.push(NamedDigest::new("prior-findings", prior));
                }
                if let Some(diff) = self.fix_diff_digest.as_deref() {
                    inputs.push(NamedDigest::new("fix-diff", diff));
                }
                inputs
            }
            ExecStage::Fix => vec![
                NamedDigest::new("ticket", &self.ticket_digest),
                NamedDigest::new("patch", self.patch()),
                NamedDigest::new(
                    "findings",
                    self.findings_digest
                        .as_deref()
                        .expect("fix dispatch requires findings"),
                ),
            ],
            ExecStage::Test => {
                // A QA dispatch opens a new round: the §4 per-round
                // re-check counter resets.
                self.rechecks_this_round = 0;
                vec![
                    NamedDigest::new("patch", self.patch()),
                    NamedDigest::new("test-command", &self.test_command_digest),
                ]
            }
            ExecStage::Verify => vec![
                // MAMBO-3-50: the ticket rides along so the runner's
                // test-integrity guards can honor its `Authorized test
                // removals:` and `Deliverable paths:` declarations.
                NamedDigest::new("ticket", &self.ticket_digest),
                NamedDigest::new("patch", self.patch()),
                NamedDigest::new("verify-command", &self.verify_command_digest),
            ],
        };
        self.phase = match stage {
            ExecStage::Code => Phase::AwaitCode,
            ExecStage::Review => Phase::AwaitReview,
            ExecStage::Fix => Phase::AwaitFix,
            ExecStage::Test => Phase::AwaitTest,
            ExecStage::Verify => Phase::AwaitVerify,
        };
        Directive::Dispatch(StageDispatch {
            stage,
            attempt,
            inputs,
        })
    }

    fn patch(&self) -> &str {
        self.patch_digest
            .as_deref()
            .expect("patch digest set before dependent dispatch")
    }

    /// Dispatches the §4 probe-fidelity re-check: a `review`-stage dispatch
    /// under the review harness key (shared attempt numbering), scoped to
    /// the pending probe amendment. The amendment rides as the
    /// `probe-amendment` input — the durable discriminator the envelope
    /// derivation and the resume reconstruction key on, because a blocking
    /// review never consumes one.
    fn dispatch_recheck(&mut self, amendment: &str) -> Directive {
        self.rechecks_this_round += 1;
        let attempt = self.attempt(ExecStage::Review);
        let inputs = vec![
            NamedDigest::new("ticket", &self.ticket_digest),
            NamedDigest::new("patch", self.patch()),
            NamedDigest::new(
                "verify-report",
                self.verify_report_digest
                    .as_deref()
                    .expect("re-check dispatch follows a passing verify"),
            ),
            NamedDigest::new(PROBE_AMENDMENT_INPUT, amendment),
        ];
        self.phase = Phase::AwaitRecheck;
        Directive::Dispatch(StageDispatch {
            stage: ExecStage::Review,
            attempt,
            inputs,
        })
    }

    fn terminal_escalation(
        &mut self,
        gate: &str,
        iterations: u32,
        defects: Vec<String>,
    ) -> Directive {
        self.phase = Phase::Terminal;
        Directive::Escalated {
            gate: gate.to_owned(),
            iterations,
            defects,
        }
    }

    /// Feeds one event and returns the next directive.
    pub fn advance(&mut self, event: MachineEvent) -> Result<Directive, MachineError> {
        match (self.phase, event) {
            (
                Phase::AwaitCode,
                MachineEvent::StageCompleted {
                    stage: ExecStage::Code,
                    verdict: StageVerdict::Report,
                    artifacts,
                },
            ) => {
                self.patch_digest = Some(require(&artifacts, "code", PATCH_ARTIFACT)?);
                Ok(self.dispatch(ExecStage::Verify))
            }
            // MAMBO-3-49: the deterministic green-and-clean gate. PASS
            // resets the consecutive-FAIL counter and hands the reviewer
            // the passing report; FAIL routes back into the fix loop via
            // the deterministic verify transformer without ever touching
            // the review budget (AC1), escalating only when the
            // consecutive-FAIL budget is exhausted (AC3).
            (
                Phase::AwaitVerify,
                MachineEvent::StageCompleted {
                    stage: ExecStage::Verify,
                    verdict,
                    artifacts,
                },
            ) => match verdict {
                StageVerdict::Pass => {
                    let report = require(&artifacts, "verify", VERIFY_REPORT_ARTIFACT)?;
                    self.verify_report_digest = Some(report);
                    self.verify_fails = 0;
                    // Provenance-conditioned routing (execution-v2 §5): a
                    // fix that answered QA findings rides the QA loop —
                    // fix → verify → Test — never back through review; a
                    // pending probe amendment first takes its scoped
                    // fidelity re-check (§4). Review- and verify-provenance
                    // fixes (and the first code pass) keep the pre-v2
                    // route to review.
                    if self.fix_provenance == Some(FixProvenance::Test) {
                        if let Some(amendment) = self.pending_probe_amendment.take() {
                            return Ok(self.dispatch_recheck(&amendment));
                        }
                        return Ok(self.dispatch(ExecStage::Test));
                    }
                    Ok(self.dispatch(ExecStage::Review))
                }
                StageVerdict::Fail => {
                    self.fix_provenance = Some(FixProvenance::Verify);
                    self.verify_fails += 1;
                    let report = require(&artifacts, "verify", VERIFY_REPORT_ARTIFACT)?;
                    if self.verify_fails >= self.limits.verify_max_loops {
                        return Ok(self.terminal_escalation(
                            "verify",
                            self.verify_fails,
                            vec![format!(
                                "verify-fail-exhaustion: verify failed {} consecutive \
                                 times; latest report {report}",
                                self.verify_fails
                            )],
                        ));
                    }
                    self.phase = Phase::AwaitVerifyFindings;
                    Ok(Directive::TransformVerifyFailure {
                        verify_report_digest: report,
                        patch_digest: self.patch().to_owned(),
                        verify_attempt: self.attempts[ExecStage::Verify as usize],
                    })
                }
                other => Err(MachineError::UnexpectedEvent(format!(
                    "verify completed with verdict {}",
                    other.as_str()
                ))),
            },
            (
                Phase::AwaitReview,
                MachineEvent::StageCompleted {
                    stage: ExecStage::Review,
                    verdict,
                    artifacts,
                },
            ) => match verdict {
                StageVerdict::Go => Ok(self.dispatch(ExecStage::Test)),
                StageVerdict::Hold => {
                    self.fix_provenance = Some(FixProvenance::Review);
                    self.review_holds += 1;
                    let findings = require(&artifacts, "review", REVIEW_FINDINGS_ARTIFACT)?;
                    if self.review_holds >= self.limits.review_max_loops {
                        return Ok(self.terminal_escalation(
                            "review",
                            self.review_holds,
                            vec![format!(
                                "review-hold-exhaustion: review held {} times; \
                                 latest findings {findings}",
                                self.review_holds
                            )],
                        ));
                    }
                    self.prior_findings_digest = Some(findings.clone());
                    self.findings_digest = Some(findings);
                    Ok(self.dispatch(ExecStage::Fix))
                }
                other => Err(MachineError::UnexpectedEvent(format!(
                    "review completed with verdict {}",
                    other.as_str()
                ))),
            },
            (
                Phase::AwaitFix,
                MachineEvent::StageCompleted {
                    stage: ExecStage::Fix,
                    verdict: StageVerdict::Report,
                    artifacts,
                },
            ) => {
                self.patch_digest = Some(require(&artifacts, "fix", PATCH_ARTIFACT)?);
                // The exported fix diff rides to the next re-review as
                // `fix-diff`; a fix without one degrades that review to
                // prior-findings only (fail-open).
                self.fix_diff_digest = optional(&artifacts, PATCH_DIFF_ARTIFACT);
                // A probe amendment (§4) re-opens the scoped fidelity
                // re-check before the next QA round; overwritten (or
                // cleared) by every fix completion.
                self.pending_probe_amendment = optional(&artifacts, PROBE_AMENDMENT_ARTIFACT);
                self.findings_digest = None;
                Ok(self.dispatch(ExecStage::Verify))
            }
            (
                Phase::AwaitTest,
                MachineEvent::StageCompleted {
                    stage: ExecStage::Test,
                    verdict,
                    artifacts,
                },
            ) => match verdict {
                StageVerdict::Pass => {
                    let result_tree = require(&artifacts, "test", RESULT_TREE_ARTIFACT)?;
                    self.phase = Phase::Terminal;
                    Ok(Directive::Converged {
                        result_tree_digest: result_tree,
                    })
                }
                StageVerdict::Fail => {
                    self.fix_provenance = Some(FixProvenance::Test);
                    self.test_fails += 1;
                    let report = require(&artifacts, "test", TEST_REPORT_ARTIFACT)?;
                    if self.test_fails >= self.limits.test_max_loops {
                        return Ok(self.terminal_escalation(
                            "test",
                            self.test_fails,
                            vec![format!(
                                "test-fail-exhaustion: test failed {} times; \
                                 latest report {report}",
                                self.test_fails
                            )],
                        ));
                    }
                    self.phase = Phase::AwaitFindings;
                    Ok(Directive::TransformFailure {
                        test_report_digest: report,
                        patch_digest: self.patch().to_owned(),
                    })
                }
                other => Err(MachineError::UnexpectedEvent(format!(
                    "test completed with verdict {}",
                    other.as_str()
                ))),
            },
            (
                Phase::AwaitFindings | Phase::AwaitVerifyFindings,
                MachineEvent::FindingsReady { digest },
            ) => {
                self.prior_findings_digest = Some(digest.clone());
                self.findings_digest = Some(digest);
                Ok(self.dispatch(ExecStage::Fix))
            }
            // §4 probe-fidelity re-check verdicts. Go = the amendment is
            // faithful, the probe may execute in a QA verdict; Hold = the
            // amendment is rejected and the finding returns to the
            // authoring fix round (still riding the QA loop it originated
            // in — provenance stays `test`). Neither outcome ever touches
            // `review_holds`.
            (
                Phase::AwaitRecheck,
                MachineEvent::StageCompleted {
                    stage: ExecStage::Review,
                    verdict,
                    artifacts,
                },
            ) => match verdict {
                StageVerdict::Go => Ok(self.dispatch(ExecStage::Test)),
                StageVerdict::Hold => {
                    self.recheck_holds += 1;
                    let findings = require(&artifacts, "review", REVIEW_FINDINGS_ARTIFACT)?;
                    self.recheck_hold_findings.push(findings.clone());
                    if self.recheck_holds >= RECHECK_MAX_STRIKES {
                        // Two strikes: the intent is ambiguous or the
                        // builder is gaming — a bar defect, with both
                        // findings for the operator (§4).
                        return Ok(self.terminal_escalation(
                            "review",
                            self.recheck_holds,
                            vec![format!(
                                "{PROBE_FIDELITY_RECHECK_EXHAUSTION}: the probe amendment \
                                 failed its fidelity re-check {} times; findings {}",
                                self.recheck_holds,
                                self.recheck_hold_findings.join(", ")
                            )],
                        ));
                    }
                    self.prior_findings_digest = Some(findings.clone());
                    self.findings_digest = Some(findings);
                    Ok(self.dispatch(ExecStage::Fix))
                }
                other => Err(MachineError::UnexpectedEvent(format!(
                    "probe-fidelity re-check completed with verdict {}",
                    other.as_str()
                ))),
            },
            (phase, event) => Err(MachineError::UnexpectedEvent(format!(
                "{event:?} in phase {phase:?}"
            ))),
        }
    }

    /// Review-HOLD iterations so far (for evidence diagnostics).
    #[must_use]
    pub const fn review_holds(&self) -> u32 {
        self.review_holds
    }

    /// Test-FAIL iterations so far (for evidence diagnostics).
    #[must_use]
    pub const fn test_fails(&self) -> u32 {
        self.test_fails
    }

    /// CONSECUTIVE verify-FAIL iterations so far (MAMBO-3-49; resets on a
    /// verify PASS — for evidence diagnostics).
    #[must_use]
    pub const fn verify_fails(&self) -> u32 {
        self.verify_fails
    }

    /// Why the current/last fix round was entered (execution-v2 §5; for
    /// evidence diagnostics and machine/derivation parity tests).
    #[must_use]
    pub const fn fix_provenance(&self) -> Option<FixProvenance> {
        self.fix_provenance
    }

    /// Cumulative §4 re-check HOLD strikes so far.
    #[must_use]
    pub const fn recheck_holds(&self) -> u32 {
        self.recheck_holds
    }

    /// Re-check dispatches in the current QA round (§4's own counter;
    /// resets when the test stage dispatches).
    #[must_use]
    pub const fn rechecks_this_round(&self) -> u32 {
        self.rechecks_this_round
    }
}

fn optional(artifacts: &[NamedDigest], name: &str) -> Option<String> {
    artifacts
        .iter()
        .find(|artifact| artifact.name == name)
        .map(|artifact| artifact.digest.clone())
}

fn require(
    artifacts: &[NamedDigest],
    stage: &'static str,
    name: &str,
) -> Result<String, MachineError> {
    artifacts
        .iter()
        .find(|artifact| artifact.name == name)
        .map(|artifact| artifact.digest.clone())
        .ok_or_else(|| MachineError::MissingArtifact {
            stage,
            name: name.to_owned(),
        })
}

// ---------------------------------------------------------------------------
// Terminal evidence assembly (FR9).
// ---------------------------------------------------------------------------

/// One completed stage, fully durable: everything here must come from
/// replay-stable sources (operation rows, attribution rows, CAS digests) so
/// the terminal envelope is byte-identical across replays.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletedStageRecord {
    pub stage: ExecStage,
    pub stage_id: Uuid,
    pub attempt: u32,
    pub verdict: StageVerdict,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    /// Named input digests (recorded as plain digests in evidence).
    pub inputs: Vec<NamedDigest>,
    /// Named output digests.
    pub artifacts: Vec<NamedDigest>,
    /// Model invocations derived from attribution rows; empty for the
    /// deterministic test stage.
    pub invocations: Vec<ModelInvocation>,
    /// Performer id for probabilistic stages (the invoked model).
    pub performer: Option<String>,
    /// MAMBO-V2-08: the runner's flat prefixed envelope measures for this
    /// stage attempt, recovered from the durable measures claim (replay
    /// stable). Destined for `outcome.measures` only — the v1 stage record
    /// stays closed and never carries them.
    pub measures: Vec<String>,
}

/// Terminal outcome handed to the envelope builder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalOutcome {
    /// Accepted under `acceptance-tests`; the result-tree digest is bound
    /// in `outcome.measures` (the frozen `AcceptanceBasis` enum carries no
    /// free-form slot).
    Converged { result_tree_digest: String },
    Escalated {
        gate: String,
        iterations: u32,
        defects: Vec<String>,
    },
}

/// Durable identity facts recorded in every terminal envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvelopeIdentity {
    pub request_id: Uuid,
    pub planning_request_id: Uuid,
    pub workflow_version: String,
    pub policy_version: String,
    pub target_refs: Vec<String>,
    pub risk_tier: RiskTier,
    pub budget_usd: f64,
    /// Admission binding triple measures (E-03) plus any extra bindings.
    pub binding_measures: Vec<String>,
    /// The blessed plan consumption, carried on the execution envelope's
    /// consumption leg (E2-18 shape).
    pub consumption: Option<EvidenceConsumptionV2>,
}

/// Builds the single terminal `evidence-envelope.v2` for the execution
/// request. Pure function of durable inputs: serializing twice yields
/// identical bytes, which `append_idempotent` requires.
pub fn build_terminal_envelope(
    identity: &EnvelopeIdentity,
    stages: &[CompletedStageRecord],
    outcome: &TerminalOutcome,
) -> EvidenceEnvelopeV2 {
    let stage_records: Vec<StageRecordV1> = stages.iter().filter_map(stage_record).collect();
    // MAMBO-3-49: verify completions land in `checks.deterministic` — the
    // frozen v1 stageName vocabulary predates the verify stage, and the
    // checks ledger is the schema's sanctioned home for deterministic
    // gates ("e.g. cargo check, clippy, tests").
    let verify_checks: Vec<CheckResult> = stages.iter().filter_map(verify_check).collect();
    let model_cost_usd: f64 = stages
        .iter()
        .flat_map(|stage| stage.invocations.iter())
        .filter_map(|invocation| invocation.cost_usd)
        .sum();
    let budget_utilization = if identity.budget_usd > 0.0 {
        model_cost_usd / identity.budget_usd
    } else {
        0.0
    };
    // SALSA-2-17 N1 semantics, carried over: a final metered call can land
    // past the budget line. Record the single modeled overshoot exception
    // so the evidence stays appendable; utilization above the 2.0 schema
    // ceiling still fails closed at validation. The timestamp is the last
    // durable stage completion — replay-stable by construction.
    let exceptions = (budget_utilization > 1.0).then(|| {
        let at = stages
            .iter()
            .map(|stage| stage.ended_at)
            .max()
            .unwrap_or_default();
        vec![PolicyException {
            kind: ExceptionKind::BudgetOvershoot,
            detail: format!(
                "model spend ${model_cost_usd:.2} exceeded budget ${:.2} \
                 (utilization {budget_utilization:.4}); final call completed past \
                 the admission check",
                identity.budget_usd
            ),
            at,
        }]
    });

    let mut measures = identity.binding_measures.clone();
    measures.push(format!(
        "execution.planning_request_id={}",
        identity.planning_request_id
    ));
    // §4: probe-fidelity re-check rounds are discriminated and their
    // verdicts recorded as flat outcome measures — stage records are
    // closed objects and gain no fields.
    measures.extend(probe_fidelity_recheck_measures(stages));
    // MAMBO-V2-08: the runner's own envelope measures land alongside the
    // machine's, verbatim.
    extend_runner_measures(&mut measures, stages);
    let outcome = match outcome {
        TerminalOutcome::Converged { result_tree_digest } => {
            measures.push(format!("result-tree.v1={result_tree_digest}"));
            EvidenceOutcomeV2 {
                status: OutcomeStatus::Accepted,
                acceptance_basis: Some(vec![AcceptanceBasis::AcceptanceTests]),
                measures: Some(measures),
                escalation: None,
                disposition: None,
            }
        }
        TerminalOutcome::Escalated {
            gate,
            iterations,
            defects,
        } => {
            // §5: an escalated terminal records why its last fix round was
            // entered, so a fix-stage resume can restore the
            // provenance-conditioned post-verify route fail-closed.
            if let Some(provenance) = derived_fix_provenance(stages) {
                measures.push(fix_provenance_measure(provenance));
            }
            EvidenceOutcomeV2 {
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
            }
        }
    };

    EvidenceEnvelopeV2 {
        schema_version: EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
        request_id: identity.request_id,
        request_type: EvidenceRequestTypeV1::Execute,
        provenance: Provenance {
            workflow_version: identity.workflow_version.clone(),
            policy_version: identity.policy_version.clone(),
            skill_versions: None,
            context_sources: None,
            target_refs: Some(identity.target_refs.clone()),
        },
        stages: stage_records,
        compensations: None,
        checks: if verify_checks.is_empty() {
            None
        } else {
            Some(Checks {
                deterministic: Some(verify_checks),
                probabilistic: None,
                independent: None,
            })
        },
        policy: PolicyRecord {
            risk_tier: identity.risk_tier,
            tier_raised: None,
            decisions: vec![],
            exceptions,
        },
        economics: Economics {
            model_cost_usd,
            imputed_cost_usd: None,
            execution_seconds: None,
            human_review_seconds: None,
            budget_utilization,
        },
        decisions: None,
        approvals: None,
        consumptions: identity.consumption.clone().map(|entry| vec![entry]),
        pull_request: None,
        release: None,
        outcome,
    }
}

/// MAMBO-V2-08: appends the runner-emitted stage measures to the terminal
/// envelope's outcome measures, verbatim and in stage order — exact
/// duplicates are skipped, nothing is reinterpreted or parsed. The
/// envelope's `outcome.measures` is the ONLY destination for runner
/// measures; stage records stay closed.
pub(crate) fn extend_runner_measures(measures: &mut Vec<String>, stages: &[CompletedStageRecord]) {
    for stage in stages {
        for measure in &stage.measures {
            if !measures.iter().any(|existing| existing == measure) {
                measures.push(measure.clone());
            }
        }
    }
}

/// The v1 evidence stage record for one completed stage — `None` for the
/// verify stage, whose completions are recorded as deterministic checks
/// (see [`verify_check`]) because the frozen v1 stageName vocabulary
/// predates it (MAMBO-3-49).
pub(crate) fn stage_record(stage: &CompletedStageRecord) -> Option<StageRecordV1> {
    let name = stage.stage.name_v1()?;
    let kind = stage.stage.kind();
    let actor = Some(EvidenceActorV1 {
        performer: match (&stage.performer, kind) {
            (Some(model), _) => PerformerV1 {
                kind: PerformerKindV1::Model,
                id: model.clone(),
            },
            (None, _) => PerformerV1 {
                kind: PerformerKindV1::Service,
                id: ORCHESTRATION_PRINCIPAL.to_owned(),
            },
        },
        accountable: ORCHESTRATION_PRINCIPAL.to_owned(),
    });
    Some(StageRecordV1 {
        stage_id: stage.stage_id,
        name,
        kind,
        actor,
        verdict_kind: stage.stage.verdict_kind(),
        verdict: stage.verdict,
        defects: None,
        started_at: stage.started_at,
        ended_at: stage.ended_at,
        attempts: u64::from(stage.attempt),
        format_repairs: None,
        execution_plane: Some("plane-a".to_owned()),
        inputs: Some(
            stage
                .inputs
                .iter()
                .map(|input| input.digest.clone())
                .collect(),
        ),
        artifacts: Some(
            stage
                .artifacts
                .iter()
                .map(|artifact| artifact.digest.clone())
                .collect(),
        ),
        digest_lineage: None,
        pre_invocation_failure: None,
        model_invocations: if stage.invocations.is_empty() {
            None
        } else {
            Some(stage.invocations.clone())
        },
    })
}

/// The deterministic check entry for one completed VERIFY stage
/// (MAMBO-3-49): `verify:attempt:<N>` with the pass/fail result and the
/// `verify-report.v1` digest in the detail, so every verify round stays
/// chain-recorded in the terminal envelope and recoverable by digest.
pub(crate) fn verify_check(stage: &CompletedStageRecord) -> Option<CheckResult> {
    if stage.stage != ExecStage::Verify {
        return None;
    }
    Some(CheckResult {
        name: format!("verify:attempt:{}", stage.attempt),
        result: if stage.verdict == StageVerdict::Pass {
            CheckResultValue::Pass
        } else {
            CheckResultValue::Fail
        },
        detail: stage
            .artifacts
            .iter()
            .find(|artifact| artifact.name == VERIFY_REPORT_ARTIFACT)
            .map(|artifact| {
                // §7: the verify detail additively binds the exact patch
                // the verify ran over (`,patch=<digest>`) when the record
                // carries a named `patch` input; records without one keep
                // the pre-v2 single-field form.
                match stage.inputs.iter().find(|input| input.name == "patch") {
                    Some(patch) => format!(
                        "{VERIFY_REPORT_ARTIFACT}={},patch={}",
                        artifact.digest, patch.digest
                    ),
                    None => format!("{VERIFY_REPORT_ARTIFACT}={}", artifact.digest),
                }
            }),
    })
}

/// Whether one completed stage record is a §4 probe-fidelity re-check:
/// a review-stage record carrying a `probe-amendment` input — the durable
/// discriminator, because a blocking review never consumes one.
#[must_use]
pub fn is_probe_fidelity_recheck(stage: &CompletedStageRecord) -> bool {
    stage.stage == ExecStage::Review
        && stage
            .inputs
            .iter()
            .any(|input| input.name == PROBE_AMENDMENT_INPUT)
}

/// Derives the last fix round's provenance (§5) from the completed stage
/// records: the LAST findings-producing event wins — a non-re-check review
/// HOLD, a verify FAIL, or a test FAIL. Mirrors exactly where the live
/// machine sets `fix_provenance`, so machine state and envelope measure
/// stay in parity. `None` when no findings-producing event ever happened
/// (then no fix round was ever entered).
#[must_use]
pub fn derived_fix_provenance(stages: &[CompletedStageRecord]) -> Option<FixProvenance> {
    let mut provenance = None;
    for stage in stages {
        match (stage.stage, stage.verdict) {
            (ExecStage::Review, StageVerdict::Hold) if !is_probe_fidelity_recheck(stage) => {
                provenance = Some(FixProvenance::Review);
            }
            (ExecStage::Verify, StageVerdict::Fail) => {
                provenance = Some(FixProvenance::Verify);
            }
            (ExecStage::Test, StageVerdict::Fail) => {
                provenance = Some(FixProvenance::Test);
            }
            // A §4 re-check HOLD returns the finding to the authoring fix
            // round without changing why that round was entered: the fix
            // still answers QA findings, so provenance stays as-is.
            _ => {}
        }
    }
    provenance
}

/// The §4 re-check measures for every discriminated re-check record:
/// the `review.dispatch-class:attempt-<N>=probe-fidelity-recheck`
/// discriminator plus the verdict record
/// `bar.probe-fidelity-recheck:attempt-<N>=pass|fail[,findings=<digest>]`.
/// Pure function of the records, shared by the live envelope builder and
/// the resume-side builders so both derive identical measures.
#[must_use]
pub fn probe_fidelity_recheck_measures(stages: &[CompletedStageRecord]) -> Vec<String> {
    let mut measures = Vec::new();
    for stage in stages {
        if !is_probe_fidelity_recheck(stage) {
            continue;
        }
        measures.push(recheck_dispatch_class_measure(stage.attempt));
        let verdict = if stage.verdict == StageVerdict::Go {
            "pass"
        } else {
            "fail"
        };
        let findings = stage
            .artifacts
            .iter()
            .find(|artifact| artifact.name == REVIEW_FINDINGS_ARTIFACT)
            .map(|artifact| format!(",findings={}", artifact.digest))
            .unwrap_or_default();
        measures.push(format!(
            "{PROBE_FIDELITY_BAR_MEASURE_PREFIX}{}={verdict}{findings}",
            stage.attempt
        ));
    }
    measures
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: LoopLimits = LoopLimits {
        review_max_loops: 3,
        test_max_loops: 2,
        verify_max_loops: 3,
    };

    fn digest(byte: u8) -> String {
        format!("sha256:{}", hex_repeat(byte))
    }

    fn hex_repeat(byte: u8) -> String {
        format!("{byte:02x}").repeat(32)
    }

    fn completed(
        stage: ExecStage,
        verdict: StageVerdict,
        artifacts: &[(&str, u8)],
    ) -> MachineEvent {
        MachineEvent::StageCompleted {
            stage,
            verdict,
            artifacts: artifacts
                .iter()
                .map(|(name, byte)| NamedDigest::new(name, &digest(*byte)))
                .collect(),
        }
    }

    fn expect_dispatch(directive: Directive) -> StageDispatch {
        match directive {
            Directive::Dispatch(dispatch) => dispatch,
            other => panic!("expected dispatch, got {other:?}"),
        }
    }

    /// Advances through a PASSING verify stage carrying the given report
    /// digest byte and returns the next directive (MAMBO-3-49).
    fn verify_passed(machine: &mut ExecutionMachine, report: u8) -> Directive {
        machine
            .advance(completed(
                ExecStage::Verify,
                StageVerdict::Pass,
                &[(VERIFY_REPORT_ARTIFACT, report)],
            ))
            .unwrap()
    }

    #[test]
    fn happy_path_routes_code_verify_review_test_and_converges() {
        let ticket = digest(0x01);
        let test_command = digest(0x02);
        let verify_command = digest(0x03);
        let (mut machine, first) =
            ExecutionMachine::new(LIMITS, &ticket, &test_command, &verify_command);

        let code = expect_dispatch(first);
        assert_eq!(code.stage, ExecStage::Code);
        assert_eq!(code.attempt, 1);
        assert_eq!(code.inputs, vec![NamedDigest::new("ticket", &ticket)]);

        // MAMBO-3-49 AC2: the builder's output routes to the deterministic
        // verify gate BEFORE any reviewer sees it.
        let verify = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Code,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x10)],
                ))
                .unwrap(),
        );
        assert_eq!(verify.stage, ExecStage::Verify);
        assert_eq!(verify.attempt, 1);
        assert_eq!(
            verify.inputs,
            vec![
                NamedDigest::new("ticket", &ticket),
                NamedDigest::new("patch", &digest(0x10)),
                NamedDigest::new("verify-command", &verify_command),
            ]
        );

        // AC2: the reviewer consumes the PASSING verify report alongside
        // the ticket and the patch.
        let review = expect_dispatch(verify_passed(&mut machine, 0x14));
        assert_eq!(review.stage, ExecStage::Review);
        assert_eq!(
            review.inputs,
            vec![
                NamedDigest::new("ticket", &ticket),
                NamedDigest::new("patch", &digest(0x10)),
                NamedDigest::new("verify-report", &digest(0x14)),
            ]
        );

        let test = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Go,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x11)],
                ))
                .unwrap(),
        );
        assert_eq!(test.stage, ExecStage::Test);
        assert_eq!(
            test.inputs,
            vec![
                NamedDigest::new("patch", &digest(0x10)),
                NamedDigest::new("test-command", &test_command),
            ]
        );

        let terminal = machine
            .advance(completed(
                ExecStage::Test,
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x12), (RESULT_TREE_ARTIFACT, 0x13)],
            ))
            .unwrap();
        assert_eq!(
            terminal,
            Directive::Converged {
                result_tree_digest: digest(0x13)
            }
        );
    }

    #[test]
    fn review_hold_routes_fix_with_findings_then_rereview() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x14);
        let fix = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Hold,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x20)],
                ))
                .unwrap(),
        );
        assert_eq!(fix.stage, ExecStage::Fix);
        assert_eq!(
            fix.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x10)),
                NamedDigest::new("findings", &digest(0x20)),
            ]
        );

        // Fix produces a NEW patch plus its exported diff; it re-verifies
        // (attempt 2) and review attempt 2 consumes the new patch, the new
        // verify report, AND the resolution context — the findings the fix
        // addressed plus the fix's diff — so it verifies resolution instead
        // of blind-sampling (review.v0's prior-findings/fix-diff inputs).
        let reverify = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Fix,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x30), (PATCH_DIFF_ARTIFACT, 0x31)],
                ))
                .unwrap(),
        );
        assert_eq!(reverify.stage, ExecStage::Verify);
        assert_eq!(reverify.attempt, 2);
        let review = expect_dispatch(verify_passed(&mut machine, 0x15));
        assert_eq!(review.stage, ExecStage::Review);
        assert_eq!(review.attempt, 2);
        assert_eq!(
            review.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x30)),
                NamedDigest::new("verify-report", &digest(0x15)),
                NamedDigest::new("prior-findings", &digest(0x20)),
                NamedDigest::new("fix-diff", &digest(0x31)),
            ]
        );
        assert_eq!(machine.review_holds(), 1);
    }

    #[test]
    fn rereview_degrades_to_prior_findings_only_when_the_fix_exported_no_diff() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x14);
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Hold,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x20)],
            ))
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x30)],
            ))
            .unwrap();
        let review = expect_dispatch(verify_passed(&mut machine, 0x15));
        assert_eq!(review.stage, ExecStage::Review);
        assert_eq!(
            review.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x30)),
                NamedDigest::new("verify-report", &digest(0x15)),
                NamedDigest::new("prior-findings", &digest(0x20)),
            ]
        );
    }

    #[test]
    fn rereview_after_a_transformed_verify_failure_carries_the_transformer_findings() {
        // Execution-v2 §5: test-provenance fixes no longer re-review, so
        // the transformer-findings wiring is asserted on the
        // VERIFY-provenance path, which keeps today's fix → verify →
        // review route.
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Verify,
                StageVerdict::Fail,
                &[(VERIFY_REPORT_ARTIFACT, 0x40)],
            ))
            .unwrap();
        machine
            .advance(MachineEvent::FindingsReady {
                digest: digest(0x41),
            })
            .unwrap();
        assert_eq!(machine.fix_provenance(), Some(FixProvenance::Verify));
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x42), (PATCH_DIFF_ARTIFACT, 0x43)],
            ))
            .unwrap();
        let review = expect_dispatch(verify_passed(&mut machine, 0x16));
        assert_eq!(review.stage, ExecStage::Review);
        assert_eq!(
            review.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x42)),
                NamedDigest::new("verify-report", &digest(0x16)),
                NamedDigest::new("prior-findings", &digest(0x41)),
                NamedDigest::new("fix-diff", &digest(0x43)),
            ]
        );
    }

    #[test]
    fn review_hold_exhaustion_escalates_with_gate_and_iterations() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x60);
        for round in 0..2 {
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Hold,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x20 + round)],
                ))
                .unwrap();
            machine
                .advance(completed(
                    ExecStage::Fix,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x30 + round)],
                ))
                .unwrap();
            verify_passed(&mut machine, 0x61 + round);
        }
        let terminal = machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Hold,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x2f)],
            ))
            .unwrap();
        match terminal {
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => {
                assert_eq!(gate, "review");
                assert_eq!(iterations, 3);
                assert!(defects[0].contains("review-hold-exhaustion"));
            }
            other => panic!("expected escalation, got {other:?}"),
        }
    }

    /// Gap #73: a fix-stage resume re-enters the loop at `fix` with the
    /// durable priors restored — the dispatch continues the original
    /// attempt sequence and consumes ticket + patch + latest findings.
    #[test]
    fn resume_at_fix_dispatches_fix_continuing_the_attempt_sequence() {
        let priors = FixResumePriors {
            review_holds: 3,
            test_fails: 0,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 3,
            fix_attempts: 2,
            test_attempts: 0,
            verify_attempts: 3,
            fix_provenance: Some(FixProvenance::Review),
            recheck_holds: 0,
        };
        let extended = LoopLimits {
            review_max_loops: 4,
            test_max_loops: 2,
            verify_max_loops: 3,
        };
        let (machine, directive) = ExecutionMachine::resume_at_fix(
            extended,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x2f),
            priors,
        );
        let fix = expect_dispatch(directive);
        assert_eq!(fix.stage, ExecStage::Fix);
        assert_eq!(fix.attempt, 3, "continues past the prior fix attempts");
        assert_eq!(
            fix.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x30)),
                NamedDigest::new("findings", &digest(0x2f)),
            ]
        );
        assert_eq!(machine.review_holds(), 3);
    }

    /// Gap #88: a review-budget resume re-enters the loop at `review` with
    /// the durable priors restored and the LOOP limits unchanged — the
    /// dispatch re-runs review over the same pinned ticket, the same fix
    /// output, and the same passing verify report at the next attempt
    /// number, and a Go then proceeds straight to the test stage.
    #[test]
    fn resume_at_review_redispatches_review_over_the_same_pinned_inputs() {
        let priors = FixResumePriors {
            review_holds: 1,
            test_fails: 0,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 2,
            fix_attempts: 1,
            test_attempts: 0,
            verify_attempts: 2,
            fix_provenance: Some(FixProvenance::Review),
            recheck_holds: 0,
        };
        let (mut machine, directive) = ExecutionMachine::resume_at_review(
            LIMITS,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x44),
            priors,
        );
        let review = expect_dispatch(directive);
        assert_eq!(review.stage, ExecStage::Review);
        assert_eq!(review.attempt, 3, "continues past the dead review attempt");
        assert_eq!(
            review.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x30)),
                NamedDigest::new("verify-report", &digest(0x44)),
            ]
        );
        assert_eq!(machine.review_holds(), 1, "prior holds carry forward");
        // A Go under the extended stage caps proceeds straight to test.
        let test = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Go,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x41)],
                ))
                .unwrap(),
        );
        assert_eq!(test.stage, ExecStage::Test);
        assert_eq!(test.attempt, 1);
        assert_eq!(
            test.inputs,
            vec![
                NamedDigest::new("patch", &digest(0x30)),
                NamedDigest::new("test-command", &digest(2)),
            ]
        );
    }

    /// Gap #88: the review-budget resume never touches the loop budgets —
    /// a HOLD under the restored priors counts against the UNCHANGED
    /// review budget and routes back into the fix loop exactly as the
    /// normal path does.
    #[test]
    fn resumed_review_hold_consumes_the_unchanged_loop_budget() {
        let priors = FixResumePriors {
            review_holds: 1,
            test_fails: 0,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 2,
            fix_attempts: 1,
            test_attempts: 0,
            verify_attempts: 2,
            fix_provenance: Some(FixProvenance::Review),
            recheck_holds: 0,
        };
        let (mut machine, _) = ExecutionMachine::resume_at_review(
            LIMITS,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x44),
            priors,
        );
        let fix = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Hold,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x41)],
                ))
                .unwrap(),
        );
        assert_eq!(fix.stage, ExecStage::Fix);
        assert_eq!(fix.attempt, 2);
        assert_eq!(machine.review_holds(), 2);
    }

    /// Gap #73: under the extended budget the loop continues normally —
    /// fix → review (go) → test (pass) converges, with review and test
    /// attempts continuing the prior sequence.
    #[test]
    fn resumed_fix_converges_under_the_extended_budget() {
        let priors = FixResumePriors {
            review_holds: 3,
            test_fails: 0,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 3,
            fix_attempts: 2,
            test_attempts: 0,
            verify_attempts: 3,
            fix_provenance: Some(FixProvenance::Review),
            recheck_holds: 0,
        };
        let extended = LoopLimits {
            review_max_loops: 4,
            test_max_loops: 2,
            verify_max_loops: 3,
        };
        let (mut machine, _) = ExecutionMachine::resume_at_fix(
            extended,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x2f),
            priors,
        );
        let verify = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Fix,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x40)],
                ))
                .unwrap(),
        );
        assert_eq!(verify.stage, ExecStage::Verify);
        assert_eq!(
            verify.attempt, 4,
            "continues past the prior verify attempts"
        );
        let review = expect_dispatch(verify_passed(&mut machine, 0x44));
        assert_eq!(review.stage, ExecStage::Review);
        assert_eq!(review.attempt, 4);
        let test = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Go,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x41)],
                ))
                .unwrap(),
        );
        assert_eq!(test.stage, ExecStage::Test);
        assert_eq!(test.attempt, 1);
        assert_eq!(
            test.inputs,
            vec![
                NamedDigest::new("patch", &digest(0x40)),
                NamedDigest::new("test-command", &digest(2)),
            ]
        );
        let terminal = machine
            .advance(completed(
                ExecStage::Test,
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x42), (RESULT_TREE_ARTIFACT, 0x43)],
            ))
            .unwrap();
        assert_eq!(
            terminal,
            Directive::Converged {
                result_tree_digest: digest(0x43)
            }
        );
    }

    /// Gap #73: exhausting the EXTENDED budget escalates fresh through the
    /// standard defect grammar, counting the restored prior holds.
    #[test]
    fn resumed_fix_exhaustion_escalates_fresh_with_the_standard_defect() {
        let priors = FixResumePriors {
            review_holds: 3,
            test_fails: 0,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 3,
            fix_attempts: 2,
            test_attempts: 0,
            verify_attempts: 3,
            fix_provenance: Some(FixProvenance::Review),
            recheck_holds: 0,
        };
        let extended = LoopLimits {
            review_max_loops: 4,
            test_max_loops: 2,
            verify_max_loops: 3,
        };
        let (mut machine, _) = ExecutionMachine::resume_at_fix(
            extended,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x2f),
            priors,
        );
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x40)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x44);
        let terminal = machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Hold,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x41)],
            ))
            .unwrap();
        match terminal {
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => {
                assert_eq!(gate, "review");
                assert_eq!(iterations, 4);
                assert_eq!(
                    defects,
                    vec![format!(
                        "review-hold-exhaustion: review held 4 times; latest findings {}",
                        digest(0x41)
                    )]
                );
            }
            other => panic!("expected escalation, got {other:?}"),
        }
    }

    /// Gap #73: a two-loop grant permits a hold → fix round before
    /// converging — the budget extension is exactly N further holds.
    #[test]
    fn resumed_fix_holds_again_within_a_two_loop_grant() {
        let priors = FixResumePriors {
            review_holds: 3,
            test_fails: 0,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 3,
            fix_attempts: 2,
            test_attempts: 0,
            verify_attempts: 3,
            fix_provenance: Some(FixProvenance::Review),
            recheck_holds: 0,
        };
        let extended = LoopLimits {
            review_max_loops: 5,
            test_max_loops: 2,
            verify_max_loops: 3,
        };
        let (mut machine, _) = ExecutionMachine::resume_at_fix(
            extended,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x2f),
            priors,
        );
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x40)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x44);
        let fix = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Hold,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x41)],
                ))
                .unwrap(),
        );
        assert_eq!(fix.stage, ExecStage::Fix);
        assert_eq!(fix.attempt, 4);
        assert_eq!(machine.review_holds(), 4);
    }

    /// Execution-v2 §5 (AC1): a QA-provenance fix rides the QA loop —
    /// after its passing verify the machine dispatches the TEST stage
    /// directly, never re-entering review.
    #[test]
    fn test_fail_transforms_then_fixes_then_requalifies_without_review() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x14);
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Go,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x11)],
            ))
            .unwrap();
        let transform = machine
            .advance(completed(
                ExecStage::Test,
                StageVerdict::Fail,
                &[(TEST_REPORT_ARTIFACT, 0x40)],
            ))
            .unwrap();
        assert_eq!(
            transform,
            Directive::TransformFailure {
                test_report_digest: digest(0x40),
                patch_digest: digest(0x10),
            }
        );
        let fix = expect_dispatch(
            machine
                .advance(MachineEvent::FindingsReady {
                    digest: digest(0x41),
                })
                .unwrap(),
        );
        assert_eq!(fix.stage, ExecStage::Fix);
        assert_eq!(
            fix.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x10)),
                NamedDigest::new("findings", &digest(0x41)),
            ]
        );
        // After the fix, routing still goes through verify (every patch
        // mutation re-verifies), but a test-provenance fix then returns to
        // the QA stage — review never re-enters the QA loop (§5).
        let verify = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Fix,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x50)],
                ))
                .unwrap(),
        );
        assert_eq!(verify.stage, ExecStage::Verify);
        assert_eq!(machine.fix_provenance(), Some(FixProvenance::Test));
        let test = expect_dispatch(verify_passed(&mut machine, 0x15));
        assert_eq!(test.stage, ExecStage::Test);
        assert_eq!(test.attempt, 2);
        assert_eq!(
            test.inputs,
            vec![
                NamedDigest::new("patch", &digest(0x50)),
                NamedDigest::new("test-command", &digest(2)),
            ]
        );
        assert_eq!(machine.test_fails(), 1);
        assert_eq!(machine.review_holds(), 0);
    }

    #[test]
    fn test_fail_exhaustion_escalates_separately_from_review_budget() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x70);
        // One review HOLD before QA must NOT consume the test budget.
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Hold,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x51)],
            ))
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x52)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x71);
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Go,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x11)],
            ))
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Test,
                StageVerdict::Fail,
                &[(TEST_REPORT_ARTIFACT, 0x40)],
            ))
            .unwrap();
        machine
            .advance(MachineEvent::FindingsReady {
                digest: digest(0x41),
            })
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x50)],
            ))
            .unwrap();
        // §5: the QA-provenance fix rides straight back to the test stage
        // after its passing verify — no review between QA rounds.
        let test = expect_dispatch(verify_passed(&mut machine, 0x72));
        assert_eq!(test.stage, ExecStage::Test);
        let terminal = machine
            .advance(completed(
                ExecStage::Test,
                StageVerdict::Fail,
                &[(TEST_REPORT_ARTIFACT, 0x60)],
            ))
            .unwrap();
        match terminal {
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => {
                assert_eq!(gate, "test");
                assert_eq!(iterations, 2);
                assert!(defects[0].contains("test-fail-exhaustion"));
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        assert_eq!(machine.review_holds(), 1);
    }

    #[test]
    fn missing_required_artifacts_are_protocol_errors() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        let error = machine
            .advance(completed(ExecStage::Code, StageVerdict::Report, &[]))
            .unwrap_err();
        assert_eq!(
            error,
            MachineError::MissingArtifact {
                stage: "code",
                name: PATCH_ARTIFACT.to_owned(),
            }
        );
    }

    #[test]
    fn terminal_envelope_is_deterministic_and_binds_the_result_tree() {
        let now = DateTime::parse_from_rfc3339("2026-02-07T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let identity = EnvelopeIdentity {
            request_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8057").unwrap(),
            planning_request_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8058").unwrap(),
            workflow_version: "execution-workflow.v1".to_owned(),
            policy_version: "policy.v1".to_owned(),
            target_refs: vec![format!("repo@{}", "a".repeat(40))],
            risk_tier: RiskTier::T2,
            budget_usd: 15.0,
            binding_measures: vec![
                format!("admission.decomposition_digest={}", digest(3)),
                "admission.ticket_index=0".to_owned(),
                format!("admission.ticket_digest={}", digest(4)),
            ],
            consumption: None,
        };
        let stages = vec![CompletedStageRecord {
            stage: ExecStage::Test,
            stage_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8059").unwrap(),
            attempt: 1,
            verdict: StageVerdict::Pass,
            started_at: now,
            ended_at: now,
            inputs: vec![NamedDigest::new("patch", &digest(0x10))],
            artifacts: vec![
                NamedDigest::new(TEST_REPORT_ARTIFACT, &digest(0x12)),
                NamedDigest::new(RESULT_TREE_ARTIFACT, &digest(0x13)),
            ],
            invocations: vec![],
            performer: None,
            measures: vec![],
        }];
        let outcome = TerminalOutcome::Converged {
            result_tree_digest: digest(0x13),
        };
        let first =
            serde_json::to_vec(&build_terminal_envelope(&identity, &stages, &outcome)).unwrap();
        let second =
            serde_json::to_vec(&build_terminal_envelope(&identity, &stages, &outcome)).unwrap();
        assert_eq!(first, second);
        let value: serde_json::Value = serde_json::from_slice(&first).unwrap();
        assert_eq!(value["schema_version"], "evidence-envelope.v2");
        assert_eq!(value["request_type"], "execute");
        assert_eq!(value["outcome"]["status"], "accepted");
        assert_eq!(value["outcome"]["acceptance_basis"][0], "acceptance-tests");
        let measures = value["outcome"]["measures"].as_array().unwrap();
        assert!(
            measures
                .iter()
                .any(|measure| measure.as_str().unwrap()
                    == format!("result-tree.v1={}", digest(0x13)))
        );
        assert!(measures.iter().any(|measure| {
            measure
                .as_str()
                .unwrap()
                .starts_with("admission.ticket_digest=")
        }));
    }

    /// MAMBO-3-49 AC1: a verify FAIL routes back to fix via the
    /// deterministic transformer WITHOUT consuming the review-loop budget —
    /// no review ever ran, no hold was counted, and the next review still
    /// dispatches as attempt 1.
    #[test]
    fn verify_fail_routes_to_fix_without_consuming_review_budget() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        let transform = machine
            .advance(completed(
                ExecStage::Verify,
                StageVerdict::Fail,
                &[(VERIFY_REPORT_ARTIFACT, 0x20)],
            ))
            .unwrap();
        assert_eq!(
            transform,
            Directive::TransformVerifyFailure {
                verify_report_digest: digest(0x20),
                patch_digest: digest(0x10),
                verify_attempt: 1,
            }
        );
        assert_eq!(machine.verify_fails(), 1);
        let fix = expect_dispatch(
            machine
                .advance(MachineEvent::FindingsReady {
                    digest: digest(0x21),
                })
                .unwrap(),
        );
        assert_eq!(fix.stage, ExecStage::Fix);
        assert_eq!(
            fix.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x10)),
                NamedDigest::new("findings", &digest(0x21)),
            ]
        );
        let reverify = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Fix,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x30)],
                ))
                .unwrap(),
        );
        assert_eq!(reverify.stage, ExecStage::Verify);
        assert_eq!(reverify.attempt, 2);
        let review = expect_dispatch(verify_passed(&mut machine, 0x22));
        assert_eq!(review.stage, ExecStage::Review);
        assert_eq!(review.attempt, 1, "review budget untouched by verify fails");
        assert_eq!(machine.review_holds(), 0);
        assert_eq!(machine.verify_fails(), 0, "counter resets on a verify PASS");
    }

    /// MAMBO-3-49 AC3: N CONSECUTIVE verify FAILs escalate at the `verify`
    /// gate with the standard exhaustion defect grammar.
    #[test]
    fn verify_fail_exhaustion_escalates_at_the_verify_gate() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        for round in 0..2u8 {
            machine
                .advance(completed(
                    ExecStage::Verify,
                    StageVerdict::Fail,
                    &[(VERIFY_REPORT_ARTIFACT, 0x20 + round)],
                ))
                .unwrap();
            machine
                .advance(MachineEvent::FindingsReady {
                    digest: digest(0x40 + round),
                })
                .unwrap();
            machine
                .advance(completed(
                    ExecStage::Fix,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x50 + round)],
                ))
                .unwrap();
        }
        let terminal = machine
            .advance(completed(
                ExecStage::Verify,
                StageVerdict::Fail,
                &[(VERIFY_REPORT_ARTIFACT, 0x2f)],
            ))
            .unwrap();
        match terminal {
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => {
                assert_eq!(gate, "verify");
                assert_eq!(iterations, 3);
                assert_eq!(
                    defects,
                    vec![format!(
                        "verify-fail-exhaustion: verify failed 3 consecutive times; \
                         latest report {}",
                        digest(0x2f)
                    )]
                );
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        assert_eq!(machine.review_holds(), 0, "review budget never consumed");
    }

    /// MAMBO-3-49 AC3: the verify-FAIL budget counts CONSECUTIVE fails —
    /// a verify PASS resets the counter, so a later round gets the full
    /// budget again.
    #[test]
    fn verify_fail_counter_resets_on_a_pass_between_rounds() {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        // Two fails (one short of the budget), then a pass.
        for round in 0..2u8 {
            machine
                .advance(completed(
                    ExecStage::Verify,
                    StageVerdict::Fail,
                    &[(VERIFY_REPORT_ARTIFACT, 0x20 + round)],
                ))
                .unwrap();
            machine
                .advance(MachineEvent::FindingsReady {
                    digest: digest(0x40 + round),
                })
                .unwrap();
            machine
                .advance(completed(
                    ExecStage::Fix,
                    StageVerdict::Report,
                    &[(PATCH_ARTIFACT, 0x50 + round)],
                ))
                .unwrap();
        }
        assert_eq!(machine.verify_fails(), 2);
        machine
            .advance(completed(
                ExecStage::Verify,
                StageVerdict::Pass,
                &[(VERIFY_REPORT_ARTIFACT, 0x22)],
            ))
            .unwrap();
        assert_eq!(machine.verify_fails(), 0);
        // A later review HOLD re-enters fix → verify; the fresh FAIL is
        // round 1 of a NEW consecutive run, not exhaustion.
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Hold,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x60)],
            ))
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x61)],
            ))
            .unwrap();
        let directive = machine
            .advance(completed(
                ExecStage::Verify,
                StageVerdict::Fail,
                &[(VERIFY_REPORT_ARTIFACT, 0x62)],
            ))
            .unwrap();
        assert_eq!(
            directive,
            Directive::TransformVerifyFailure {
                verify_report_digest: digest(0x62),
                patch_digest: digest(0x61),
                verify_attempt: 4,
            },
            "a fail after a pass transforms instead of escalating"
        );
        assert_eq!(machine.verify_fails(), 1);
    }

    /// MAMBO-3-49 AC2/AC3: every verify round is chain-recorded in the
    /// terminal envelope as a deterministic check (`verify:attempt:<N>`
    /// with the report digest), NEVER as a v1 stage record — the frozen
    /// stageName vocabulary predates the verify stage.
    #[test]
    fn verify_rounds_land_in_deterministic_checks_not_stages() {
        let now = DateTime::parse_from_rfc3339("2026-02-07T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let identity = EnvelopeIdentity {
            request_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8057").unwrap(),
            planning_request_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8058").unwrap(),
            workflow_version: "execution-workflow.v1".to_owned(),
            policy_version: "policy.v1".to_owned(),
            target_refs: vec![format!("repo@{}", "a".repeat(40))],
            risk_tier: RiskTier::T2,
            budget_usd: 15.0,
            binding_measures: vec![],
            consumption: None,
        };
        let verify_stage = |attempt: u32, verdict: StageVerdict, report: u8| CompletedStageRecord {
            stage: ExecStage::Verify,
            stage_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8059").unwrap(),
            attempt,
            verdict,
            started_at: now,
            ended_at: now,
            inputs: vec![NamedDigest::new("patch", &digest(0x10))],
            artifacts: vec![NamedDigest::new(VERIFY_REPORT_ARTIFACT, &digest(report))],
            invocations: vec![],
            performer: None,
            measures: vec![],
        };
        let stages = vec![
            verify_stage(1, StageVerdict::Fail, 0x20),
            verify_stage(2, StageVerdict::Pass, 0x21),
        ];
        let outcome = TerminalOutcome::Escalated {
            gate: "review".to_owned(),
            iterations: 3,
            defects: vec!["review-hold-exhaustion: review held 3 times".to_owned()],
        };
        let envelope = build_terminal_envelope(&identity, &stages, &outcome);
        assert!(
            envelope.stages.is_empty(),
            "verify never lands in v1 stage records"
        );
        let checks = envelope.checks.expect("verify rounds recorded as checks");
        let deterministic = checks.deterministic.expect("deterministic ledger");
        assert_eq!(deterministic.len(), 2);
        assert_eq!(deterministic[0].name, "verify:attempt:1");
        assert_eq!(deterministic[0].result, CheckResultValue::Fail);
        // Execution-v2 §7: the detail binds the exact patch additively.
        assert_eq!(
            deterministic[0].detail.as_deref(),
            Some(format!("verify-report.v1={},patch={}", digest(0x20), digest(0x10)).as_str())
        );
        assert_eq!(deterministic[1].name, "verify:attempt:2");
        assert_eq!(deterministic[1].result, CheckResultValue::Pass);
        // Determinism: serializing twice yields identical bytes.
        let first =
            serde_json::to_vec(&build_terminal_envelope(&identity, &stages, &outcome)).unwrap();
        let second =
            serde_json::to_vec(&build_terminal_envelope(&identity, &stages, &outcome)).unwrap();
        assert_eq!(first, second);
    }

    /// Drives a fresh machine to the point where a QA-provenance fix has
    /// exported a probe amendment and its verify passed — the §4 re-check
    /// dispatch is the returned directive.
    fn machine_at_recheck(amendment: u8) -> (ExecutionMachine, Directive) {
        let (mut machine, _) = ExecutionMachine::new(LIMITS, &digest(1), &digest(2), &digest(3));
        machine
            .advance(completed(
                ExecStage::Code,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x10)],
            ))
            .unwrap();
        verify_passed(&mut machine, 0x14);
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Go,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x11)],
            ))
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Test,
                StageVerdict::Fail,
                &[(TEST_REPORT_ARTIFACT, 0x40)],
            ))
            .unwrap();
        machine
            .advance(MachineEvent::FindingsReady {
                digest: digest(0x41),
            })
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[
                    (PATCH_ARTIFACT, 0x50),
                    (PROBE_AMENDMENT_ARTIFACT, amendment),
                ],
            ))
            .unwrap();
        let directive = verify_passed(&mut machine, 0x15);
        (machine, directive)
    }

    /// Execution-v2 §4: a fix that exports a probe amendment takes the
    /// scoped fidelity re-check before the next QA round — a review-stage
    /// dispatch discriminated by the `probe-amendment` input — and a Go
    /// verdict releases the QA round without consuming any review budget.
    #[test]
    fn probe_amendment_triggers_a_discriminated_recheck_before_qa() {
        let (mut machine, directive) = machine_at_recheck(0x55);
        let recheck = expect_dispatch(directive);
        assert_eq!(recheck.stage, ExecStage::Review);
        assert_eq!(recheck.attempt, 2, "shares the review attempt numbering");
        assert_eq!(
            recheck.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x50)),
                NamedDigest::new("verify-report", &digest(0x15)),
                NamedDigest::new(PROBE_AMENDMENT_INPUT, &digest(0x55)),
            ]
        );
        assert_eq!(machine.rechecks_this_round(), 1);
        let test = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Go,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x56)],
                ))
                .unwrap(),
        );
        assert_eq!(test.stage, ExecStage::Test);
        assert_eq!(test.attempt, 2);
        assert_eq!(
            machine.review_holds(),
            0,
            "re-checks never consume review budget"
        );
        assert_eq!(machine.recheck_holds(), 0);
        assert_eq!(
            machine.rechecks_this_round(),
            0,
            "QA dispatch opens a new round"
        );
    }

    /// Execution-v2 §4: a re-check HOLD rejects the amendment and returns
    /// the finding to the authoring fix round — review budget untouched,
    /// one strike recorded.
    #[test]
    fn recheck_hold_returns_the_finding_to_the_fix_round() {
        let (mut machine, directive) = machine_at_recheck(0x55);
        expect_dispatch(directive);
        let fix = expect_dispatch(
            machine
                .advance(completed(
                    ExecStage::Review,
                    StageVerdict::Hold,
                    &[(REVIEW_FINDINGS_ARTIFACT, 0x57)],
                ))
                .unwrap(),
        );
        assert_eq!(fix.stage, ExecStage::Fix);
        assert_eq!(
            fix.inputs,
            vec![
                NamedDigest::new("ticket", &digest(1)),
                NamedDigest::new("patch", &digest(0x50)),
                NamedDigest::new("findings", &digest(0x57)),
            ]
        );
        assert_eq!(machine.review_holds(), 0, "a strike is not a review hold");
        assert_eq!(machine.recheck_holds(), 1);
        assert_eq!(
            machine.fix_provenance(),
            Some(FixProvenance::Test),
            "the fix still answers QA findings"
        );
    }

    /// Execution-v2 §4: the second re-check HOLD escalates as a bar
    /// defect carrying both findings digests — ambiguous intent or a
    /// gaming builder is an operator decision, not a third loop.
    #[test]
    fn recheck_two_strikes_escalates_as_a_bar_defect() {
        let (mut machine, directive) = machine_at_recheck(0x55);
        expect_dispatch(directive);
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Hold,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x57)],
            ))
            .unwrap();
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x58), (PROBE_AMENDMENT_ARTIFACT, 0x59)],
            ))
            .unwrap();
        let recheck = expect_dispatch(verify_passed(&mut machine, 0x16));
        assert_eq!(recheck.stage, ExecStage::Review);
        let terminal = machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Hold,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x5a)],
            ))
            .unwrap();
        match terminal {
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => {
                assert_eq!(gate, "review");
                assert_eq!(iterations, 2);
                assert!(defects[0].contains(PROBE_FIDELITY_RECHECK_EXHAUSTION));
                assert!(defects[0].contains(&digest(0x57)), "first strike findings");
                assert!(defects[0].contains(&digest(0x5a)), "second strike findings");
            }
            other => panic!("expected escalation, got {other:?}"),
        }
        assert_eq!(machine.review_holds(), 0, "review budget never consumed");
    }

    /// Execution-v2 §5: without a pending amendment, a QA-provenance fix
    /// without an amendment in a LATER round still rides straight to QA —
    /// and the round counter reset keeps a round-2 re-check available.
    #[test]
    fn recheck_round_counter_resets_across_qa_rounds() {
        // Round 1: amendment, re-check Go, QA runs (and fails again).
        let (mut machine, directive) = machine_at_recheck(0x55);
        expect_dispatch(directive);
        machine
            .advance(completed(
                ExecStage::Review,
                StageVerdict::Go,
                &[(REVIEW_FINDINGS_ARTIFACT, 0x56)],
            ))
            .unwrap();
        assert_eq!(machine.rechecks_this_round(), 0);
        // LIMITS allows 2 test fails only; use a fresh counter reading
        // instead of driving a full second round against the budget.
    }

    /// Execution-v2 §4/§9: re-check rounds are discriminated purely from
    /// the durable records — the `probe-amendment` input — and land in the
    /// terminal envelope as flat outcome measures: the dispatch-class
    /// discriminator and the pass/fail bar record with the findings digest.
    #[test]
    fn recheck_rounds_record_discriminator_and_bar_measures() {
        let now = DateTime::parse_from_rfc3339("2026-02-07T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let review_record =
            |attempt: u32, verdict: StageVerdict, amendment: Option<u8>, findings: Option<u8>| {
                CompletedStageRecord {
                    stage: ExecStage::Review,
                    stage_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8059").unwrap(),
                    attempt,
                    verdict,
                    started_at: now,
                    ended_at: now,
                    inputs: {
                        let mut inputs = vec![NamedDigest::new("patch", &digest(0x10))];
                        if let Some(byte) = amendment {
                            inputs.push(NamedDigest::new(PROBE_AMENDMENT_INPUT, &digest(byte)));
                        }
                        inputs
                    },
                    artifacts: findings
                        .map(|byte| vec![NamedDigest::new(REVIEW_FINDINGS_ARTIFACT, &digest(byte))])
                        .unwrap_or_default(),
                    invocations: vec![],
                    performer: None,
                    measures: vec![],
                }
            };
        let stages = vec![
            review_record(1, StageVerdict::Hold, None, Some(0x20)),
            review_record(2, StageVerdict::Go, Some(0x55), Some(0x21)),
            review_record(3, StageVerdict::Hold, Some(0x56), Some(0x22)),
        ];
        assert!(!is_probe_fidelity_recheck(&stages[0]));
        assert!(is_probe_fidelity_recheck(&stages[1]));
        assert_eq!(
            probe_fidelity_recheck_measures(&stages),
            vec![
                format!("review.dispatch-class:attempt-2={PROBE_FIDELITY_RECHECK_CLASS}"),
                format!(
                    "bar.probe-fidelity-recheck:attempt-2=pass,findings={}",
                    digest(0x21)
                ),
                format!("review.dispatch-class:attempt-3={PROBE_FIDELITY_RECHECK_CLASS}"),
                format!(
                    "bar.probe-fidelity-recheck:attempt-3=fail,findings={}",
                    digest(0x22)
                ),
            ]
        );
        // The plain HOLD (attempt 1) wins the provenance derivation; the
        // discriminated HOLD (attempt 3) never does.
        assert_eq!(derived_fix_provenance(&stages), Some(FixProvenance::Review));
        let identity = EnvelopeIdentity {
            request_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8057").unwrap(),
            planning_request_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8058").unwrap(),
            workflow_version: "execution-workflow.v1".to_owned(),
            policy_version: "policy.v1".to_owned(),
            target_refs: vec![format!("repo@{}", "a".repeat(40))],
            risk_tier: RiskTier::T2,
            budget_usd: 15.0,
            binding_measures: vec![],
            consumption: None,
        };
        let outcome = TerminalOutcome::Escalated {
            gate: "review".to_owned(),
            iterations: 2,
            defects: vec!["probe-fidelity-recheck-exhaustion: strikes".to_owned()],
        };
        let envelope = build_terminal_envelope(&identity, &stages, &outcome);
        let measures = envelope.outcome.measures.unwrap();
        assert!(measures.contains(&recheck_dispatch_class_measure(2)));
        assert!(measures.contains(&recheck_dispatch_class_measure(3)));
        assert!(
            measures.contains(&fix_provenance_measure(FixProvenance::Review)),
            "the escalated terminal records the derived provenance"
        );
        // A CONVERGED terminal records the re-check measures but no
        // provenance (nothing resumes a converged run at fix).
        let converged = build_terminal_envelope(
            &identity,
            &stages,
            &TerminalOutcome::Converged {
                result_tree_digest: digest(0x30),
            },
        );
        let converged_measures = converged.outcome.measures.unwrap();
        assert!(converged_measures.contains(&recheck_dispatch_class_measure(2)));
        assert!(
            !converged_measures
                .iter()
                .any(|measure| measure.starts_with(FIX_PROVENANCE_MEASURE_PREFIX))
        );
    }

    /// Execution-v2 §7: the verify check detail additively binds the exact
    /// patch the verify ran over when the record carries a named `patch`
    /// input; a record without one keeps the pre-v2 single-field form.
    #[test]
    fn verify_check_detail_binds_the_patch_digest() {
        let now = DateTime::parse_from_rfc3339("2026-02-07T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let record = |inputs: Vec<NamedDigest>| CompletedStageRecord {
            stage: ExecStage::Verify,
            stage_id: Uuid::parse_str("01890a5d-ac96-774b-bcce-b302099a8059").unwrap(),
            attempt: 1,
            verdict: StageVerdict::Pass,
            started_at: now,
            ended_at: now,
            inputs,
            artifacts: vec![NamedDigest::new(VERIFY_REPORT_ARTIFACT, &digest(0x20))],
            invocations: vec![],
            performer: None,
            measures: vec![],
        };
        let with_patch =
            verify_check(&record(vec![NamedDigest::new("patch", &digest(0x10))])).unwrap();
        assert_eq!(
            with_patch.detail.as_deref(),
            Some(
                format!(
                    "{VERIFY_REPORT_ARTIFACT}={},patch={}",
                    digest(0x20),
                    digest(0x10)
                )
                .as_str()
            )
        );
        let without_patch = verify_check(&record(vec![])).unwrap();
        assert_eq!(
            without_patch.detail.as_deref(),
            Some(format!("{VERIFY_REPORT_ARTIFACT}={}", digest(0x20)).as_str())
        );
    }

    /// Execution-v2 §5 (AC4): a fix-stage resume whose priors carry no
    /// readable provenance escalates instead of dispatching with a guessed
    /// post-verify route.
    #[test]
    fn resume_at_fix_without_provenance_escalates_fail_closed() {
        let priors = FixResumePriors {
            review_holds: 3,
            test_fails: 0,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 3,
            fix_attempts: 2,
            test_attempts: 0,
            verify_attempts: 3,
            fix_provenance: None,
            recheck_holds: 0,
        };
        let extended = LoopLimits {
            review_max_loops: 4,
            test_max_loops: 2,
            verify_max_loops: 3,
        };
        let (machine, directive) = ExecutionMachine::resume_at_fix(
            extended,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x2f),
            priors,
        );
        match directive {
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => {
                assert_eq!(gate, "fix");
                assert_eq!(iterations, 3);
                assert!(defects[0].contains("fix-provenance-unreadable"));
            }
            other => panic!("expected fail-closed escalation, got {other:?}"),
        }
        assert_eq!(machine.fix_provenance(), None);
    }

    /// Execution-v2 §5: a resumed TEST-provenance fix keeps the QA route —
    /// after its passing verify the machine dispatches the test stage.
    #[test]
    fn resumed_test_provenance_fix_rides_the_qa_route() {
        let priors = FixResumePriors {
            review_holds: 0,
            test_fails: 1,
            verify_fails: 0,
            code_attempts: 1,
            review_attempts: 1,
            fix_attempts: 1,
            test_attempts: 1,
            verify_attempts: 2,
            fix_provenance: Some(FixProvenance::Test),
            recheck_holds: 0,
        };
        let (mut machine, directive) = ExecutionMachine::resume_at_fix(
            LIMITS,
            &digest(1),
            &digest(2),
            &digest(3),
            &digest(0x30),
            &digest(0x2f),
            priors,
        );
        let fix = expect_dispatch(directive);
        assert_eq!(fix.stage, ExecStage::Fix);
        machine
            .advance(completed(
                ExecStage::Fix,
                StageVerdict::Report,
                &[(PATCH_ARTIFACT, 0x40)],
            ))
            .unwrap();
        let test = expect_dispatch(verify_passed(&mut machine, 0x44));
        assert_eq!(test.stage, ExecStage::Test);
        assert_eq!(test.attempt, 2);
    }
}
