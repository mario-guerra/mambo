//! MAMBO-3-63 — the design-verify step: the deterministic half of the
//! architecture layer.
//!
//! Between architecture acceptance (the critique stage's GO) and
//! decomposition dispatch, this step decides whether the accepted design
//! honors the ratified requirements document's named invariants
//! (MAMBO-3-62). The trust model is MAMBO-3-49's, one layer up: the
//! architecture stage's model may *write* the formal spec, but a
//! deterministic model checker — the pinned MAMBO-3-54 headless TLC
//! toolchain, SHA-256-verified before every use — decides whether it
//! holds. No model runs here and no new stage exists; the step is
//! machinery inside the decomposition run's critique stage execution, so
//! the frozen stage-name vocabulary and the Gate-D machine topology are
//! both untouched.
//!
//! Three outcomes, all recorded as `design-verify-report.v1` evidence:
//!
//! - **PASS** — every `formal: required` component's spec checked clean.
//!   The per-component transcript digests ride the critique stage record,
//!   so Gate D ratification visibly includes the design evidence.
//! - **FAIL** — a fail-closed declaration finding, or a counterexample.
//!   The critique verdict becomes a HOLD whose defects are the findings,
//!   and the verbatim counterexample trace is threaded into the
//!   architecture revise loop as stage input (the MAMBO-3-47
//!   rejection-note precedent). The existing critique/revise loop budget
//!   bounds the retries; exhaustion escalates at the critique gate with
//!   the design-verify findings as its named defects.
//! - **SKIP** — no component triggers the formal layer. The explicit skip
//!   records every component's justification and *no checker runs*.
//!
//! The checker is a seam ([`DesignChecker`]): production resolves the
//! pinned MAMBO-3-54 runner, and tests script its outputs through a fake
//! (the MAMBO-3-51 host-tool convention), so `cargo test` never invokes
//! Java, never downloads a jar, and never runs TLC.

use crate::design_manifest::{
    ComponentReport, ComponentSpec, ComponentStatus, DesignVerifyReport, FormalRisk,
    RULE_CHECKER_UNAVAILABLE, RULE_PROPERTY_VIOLATED, ReportStatus, covering_properties,
    extract_manifest, manifest_findings, parse_manifest,
};
use crate::workflow::{MEDIA_TYPE_PLAIN, PlanningError, put_bytes, put_json};
use artifact_store::ArtifactStore;
use contracts::prd_lint;
use stage_runner::sha256_artifact_ref;
use std::path::{Path, PathBuf};

/// Logical artifact carrying the design-verify report.
pub const DESIGN_VERIFY_REPORT_ARTIFACT: &str = "design-verify-report.v1";
/// Logical artifact a failed design-verify threads into the architecture
/// revise loop: the findings and, verbatim, the counterexample trace the
/// pinned checker produced. The key is consumed (and removed) by the
/// revise stage, so the trace reaches the revise prompt and nothing
/// downstream — the MAMBO-3-47 rejection-note threading, one layer up.
pub const DESIGN_VERIFY_TRACE_ARTIFACT: &str = "design-verify-trace.v1";
/// The deterministic gate this step reports under.
pub const DESIGN_VERIFY_GATE: &str = "design-verify";
/// The pinned MAMBO-3-54 TLC runner this step invokes, relative to the
/// repository root. Never a crate dependency, never on `cargo test`'s
/// execution path.
pub const PINNED_RUNNER: &str = "scripts/design-verify.sh";
/// Exit status the pinned runner reserves for a design finding — a
/// checked property is violated, or the model contains unreachable
/// (zero-coverage) actions whose failure paths were therefore never
/// exercised — as opposed to "the checker could not run". The transcript
/// names which finding it is.
pub const VIOLATION_EXIT_CODE: i32 = 2;

/// What the pinned checker reported for one component's spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckerOutcome {
    /// `true` iff every checked property held.
    pub holds: bool,
    /// The checker's verbatim transcript. On a violation this carries the
    /// counterexample trace, which is what reaches the revise prompt.
    pub transcript: String,
}

/// The model-checker seam. Production resolves the pinned MAMBO-3-54
/// toolchain ([`PinnedTlcChecker`]); tests script outcomes through a fake,
/// so no host tool is ever on `cargo test`'s execution path.
pub trait DesignChecker: Send {
    /// Checks one component's spec. `Err` means the checker could not run
    /// to a verdict (missing toolchain, digest mismatch, crash) — never
    /// "the properties do not hold", which is `Ok(holds: false)`.
    fn check(&mut self, component: &str, spec: &ComponentSpec) -> Result<CheckerOutcome, String>;
}

/// The default wall-clock budget for one component's TLC run. A sound,
/// bounded design spec checks in seconds; a spec whose state space is
/// unbounded (an unconstrained counter, a missing state constraint) never
/// terminates, and without a budget the whole decomposition run wedges
/// behind an immortal checker process. Override per deployment with
/// `MAMBO_DESIGN_VERIFY_BUDGET_SECS`.
pub const DEFAULT_CHECK_BUDGET_SECS: u64 = 600;

/// The production checker: the pinned, SHA-256-verified MAMBO-3-54 TLC
/// toolchain, invoked headlessly through [`PINNED_RUNNER`]. Constructing
/// one runs nothing; only [`DesignChecker::check`] spawns the runner, and
/// only a `formal: required` component reaches it.
#[derive(Debug, Clone)]
pub struct PinnedTlcChecker {
    repository_root: PathBuf,
    budget: std::time::Duration,
}

impl PinnedTlcChecker {
    /// Binds the checker to a repository root. No IO beyond reading the
    /// optional `MAMBO_DESIGN_VERIFY_BUDGET_SECS` override.
    pub fn new(repository_root: impl Into<PathBuf>) -> Self {
        let budget_secs = std::env::var("MAMBO_DESIGN_VERIFY_BUDGET_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_CHECK_BUDGET_SECS);
        Self {
            repository_root: repository_root.into(),
            budget: std::time::Duration::from_secs(budget_secs),
        }
    }

    /// Overrides the wall-clock budget for one component's checker run.
    #[must_use]
    pub fn with_budget(mut self, budget: std::time::Duration) -> Self {
        self.budget = budget;
        self
    }

    /// The pinned runner this checker invokes — the MAMBO-3-54 script, and
    /// nothing else.
    #[must_use]
    pub fn runner_path(&self) -> PathBuf {
        self.repository_root.join(PINNED_RUNNER)
    }

    /// The exact argv the checker spawns for one component's spec
    /// directory. Pure: auditable without running anything.
    #[must_use]
    pub fn argv(&self, spec_dir: &Path, module: &str) -> Vec<String> {
        vec![
            self.runner_path().to_string_lossy().into_owned(),
            spec_dir.to_string_lossy().into_owned(),
            module.to_owned(),
        ]
    }

    /// Runs the pinned runner under the wall-clock budget, in its own
    /// process group so an overrun kills TLC itself, not just the wrapper
    /// script. Returns the exit status (`None` iff killed by a signal) and
    /// the combined transcript. An overrun is an `Err` — "could not run to
    /// a verdict" — never "the properties hold".
    fn run_bounded(
        &self,
        component: &str,
        spec_dir: &Path,
        module: &str,
    ) -> Result<(Option<i32>, String), String> {
        use std::os::unix::process::CommandExt as _;
        let argv = self.argv(spec_dir, module);
        let stdout_path = spec_dir.join("runner-stdout.log");
        let stderr_path = spec_dir.join("runner-stderr.log");
        let open = |path: &Path| {
            std::fs::File::create(path)
                .map_err(|error| format!("checker transcript file for {component} failed: {error}"))
        };
        let mut child = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(std::process::Stdio::null())
            .stdout(open(&stdout_path)?)
            .stderr(open(&stderr_path)?)
            .process_group(0)
            .spawn()
            .map_err(|error| {
                format!("the pinned checker {PINNED_RUNNER} did not start: {error}")
            })?;
        let deadline = std::time::Instant::now() + self.budget;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {}
                Err(error) => {
                    break_process_group(&mut child);
                    let _ = child.wait();
                    return Err(format!(
                        "waiting on the pinned checker for {component} failed: {error}"
                    ));
                }
            }
            if std::time::Instant::now() >= deadline {
                break_process_group(&mut child);
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        };
        let mut transcript =
            std::fs::read_to_string(&stdout_path).unwrap_or_else(|_| String::new());
        transcript
            .push_str(&std::fs::read_to_string(&stderr_path).unwrap_or_else(|_| String::new()));
        match status {
            Some(status) => Ok((status.code(), transcript)),
            None => Err(format!(
                "the pinned checker exceeded its {}s budget for component {component:?} without \
                 reaching a verdict. The spec's state space is likely unbounded: give every \
                 monotonically growing variable a CONSTANT bound or add a state constraint, so \
                 TLC explores a finite space.",
                self.budget.as_secs()
            )),
        }
    }
}

/// Kills the process group rooted at the child (spawned with
/// `process_group(0)`, so the group id equals the child pid). Via `kill(1)`
/// to stay dependency-free, in the form `-KILL -- -<pgid>`: procps-ng
/// misparses the shorthand `kill -KILL -<pid>` for multi-digit pids into a
/// signal-everything — inside a stage container that SIGKILLed every
/// workload process including the agent ("agent exited with 137"), and in
/// other runs delivered nothing, leaving the budget unenforced. The `--`
/// disambiguates the negative pid as an operand on both procps-ng and BSD
/// kill; the seemingly-cleaner `-s KILL -- -<pgid>` is rejected outright
/// by procps-ng (usage error), so it must not be used here. `Child::kill`
/// is the fork-free backstop: it is a direct syscall on the immediate
/// child, so the `wait` that follows always returns promptly even if
/// spawning `kill(1)` itself fails (for example under memory pressure).
fn break_process_group(child: &mut std::process::Child) {
    let _ = std::process::Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .status();
    let _ = child.kill();
}

/// Composes the no-verdict checker error, appending a diagnostic hint for
/// TLC failure modes whose raw message reliably misleads the revise loop.
/// The known case: an unparenthesized `IF/THEN/ELSE` in a primed-variable
/// assignment swallows every following `/\` conjunct into the ELSE branch,
/// so TLC reports the swallowed assignments as "not assigned" even though
/// they are present in the action text.
fn no_verdict_detail(status: Option<i32>, transcript: &str) -> String {
    let mut detail = format!(
        "the pinned checker exited {} without a verdict:\n{transcript}",
        status.map_or_else(|| "on a signal".to_owned(), |code| code.to_string())
    );
    if transcript.contains("not completely specified by action") {
        detail.push_str(
            "\n\nHint: if the named action does assign the listed variables, check for an \
             unparenthesized IF/THEN/ELSE inside the action: the ELSE branch extends as far \
             right as possible and swallows every following /\\ conjunct, so those assignments \
             parse as part of the ELSE expression. Wrap the whole IF expression in parentheses, \
             e.g. `x' = (IF guard THEN a ELSE b) /\\ y' = y`.",
        );
    }
    detail
}

impl DesignChecker for PinnedTlcChecker {
    fn check(&mut self, component: &str, spec: &ComponentSpec) -> Result<CheckerOutcome, String> {
        let spec_dir = self
            .repository_root
            .join(".tmp/design-verify")
            .join(uuid::Uuid::now_v7().to_string());
        std::fs::create_dir_all(&spec_dir)
            .map_err(|error| format!("design-verify workspace for {component} failed: {error}"))?;
        let write = |name: String, content: &str| {
            std::fs::write(spec_dir.join(&name), content)
                .map_err(|error| format!("writing {name} for {component} failed: {error}"))
        };
        let outcome = write(format!("{}.tla", spec.module), &spec.tla)
            .and_then(|()| write(format!("{}.cfg", spec.module), &spec.cfg))
            .and_then(|()| self.run_bounded(component, &spec_dir, &spec.module))
            .and_then(|(status, transcript)| match status {
                Some(0) => Ok(CheckerOutcome {
                    holds: true,
                    transcript,
                }),
                Some(code) if code == VIOLATION_EXIT_CODE => Ok(CheckerOutcome {
                    holds: false,
                    transcript,
                }),
                other => Err(no_verdict_detail(other, &transcript)),
            });
        let _ = std::fs::remove_dir_all(&spec_dir);
        outcome
    }
}

/// The step's decision, with everything the caller must persist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignVerdict {
    /// The report recorded as evidence on the program chain.
    pub report: DesignVerifyReport,
    /// Every fail-closed finding, in decision order. Empty iff the step
    /// passed or recorded the justified skip.
    pub findings: Vec<String>,
    /// The verbatim counterexample trace to thread into the revise loop.
    /// Present only on a checker violation — a declaration finding is its
    /// own remedy and carries no trace.
    pub trace: Option<String>,
    /// Checker transcripts, by component, in check order.
    pub transcripts: Vec<(String, String)>,
}

impl DesignVerdict {
    /// `true` when decomposition may proceed: every required component
    /// verified, or the whole architecture recorded its justified skip.
    #[must_use]
    pub fn proceeds(&self) -> bool {
        self.findings.is_empty()
    }
}

/// Runs the design-verify step over an accepted architecture spec. Pure
/// except for the injected checker: the manifest is read from the spec's
/// own bytes, the behavioral `INV-` ids from the ratified requirements
/// document, and no checker is invoked until every declaration finding is
/// clean (a fail-closed finding never spends a checker run).
pub fn evaluate(
    architecture_spec: &str,
    ratified_prd: &str,
    checker: &mut dyn DesignChecker,
) -> DesignVerdict {
    let declared: Option<Vec<String>> = prd_lint::named_invariants(ratified_prd)
        .map(|invariants| invariants.into_iter().map(|entry| entry.id).collect());
    let manifest = match extract_manifest(architecture_spec).and_then(|body| parse_manifest(&body))
    {
        Ok(manifest) => manifest,
        Err(finding) => {
            return DesignVerdict {
                report: DesignVerifyReport::refused(finding.clone()),
                findings: vec![finding],
                trace: None,
                transcripts: Vec::new(),
            };
        }
    };
    let declaration_findings = manifest_findings(&manifest, declared.as_deref());
    let mut components = Vec::with_capacity(manifest.components.len());
    let mut findings = declaration_findings.clone();
    let mut transcripts = Vec::new();
    let mut traces = Vec::new();
    for component in &manifest.components {
        let own: Vec<String> =
            crate::design_manifest::component_findings(component, declared.as_deref());
        // Fail closed before spending a checker run: a component whose
        // declaration does not read cannot be checked, and a run whose
        // declarations do not read is refused as a whole.
        if !declaration_findings.is_empty() {
            components.push(ComponentReport {
                name: component.name.clone(),
                formal: component.formal,
                status: if own.is_empty() && component.formal == FormalRisk::None {
                    ComponentStatus::Skipped
                } else {
                    ComponentStatus::Failed
                },
                justification: component.justification.clone(),
                invariants: component.invariants.clone(),
                properties: Vec::new(),
                transcript_digest: None,
                findings: own,
            });
            continue;
        }
        if component.formal == FormalRisk::None {
            components.push(ComponentReport {
                name: component.name.clone(),
                formal: component.formal,
                status: ComponentStatus::Skipped,
                justification: component.justification.clone(),
                invariants: Vec::new(),
                properties: Vec::new(),
                transcript_digest: None,
                findings: Vec::new(),
            });
            continue;
        }
        let spec = component
            .spec
            .as_ref()
            .expect("a required component with no finding ships its spec");
        let (status, digest, component_findings) = match checker.check(&component.name, spec) {
            Ok(outcome) => {
                transcripts.push((component.name.clone(), outcome.transcript.clone()));
                let digest = sha256_artifact_ref(outcome.transcript.as_bytes());
                if outcome.holds {
                    (ComponentStatus::Checked, Some(digest), Vec::new())
                } else {
                    let finding = format!(
                        "{RULE_PROPERTY_VIOLATED}: the pinned checker refuted component {:?}'s \
                         design spec `{}`; the counterexample trace is the remedy input",
                        component.name, spec.module
                    );
                    traces.push(format!(
                        "COMPONENT {} (spec {}, invariants {}):\n{}",
                        component.name,
                        spec.module,
                        component.invariants.join(", "),
                        outcome.transcript
                    ));
                    (ComponentStatus::Failed, Some(digest), vec![finding])
                }
            }
            Err(error) => (
                ComponentStatus::Failed,
                None,
                vec![format!(
                    "{RULE_CHECKER_UNAVAILABLE}: the pinned checker could not verify component \
                     {:?}: {error}",
                    component.name
                )],
            ),
        };
        findings.extend(component_findings.iter().cloned());
        components.push(ComponentReport {
            name: component.name.clone(),
            formal: component.formal,
            status,
            justification: component.justification.clone(),
            invariants: component.invariants.clone(),
            properties: covering_properties(spec),
            transcript_digest: digest,
            findings: component_findings,
        });
    }
    let status = if !findings.is_empty() {
        ReportStatus::Failed
    } else if manifest.is_all_skipped() {
        ReportStatus::Skipped
    } else {
        ReportStatus::Passed
    };
    DesignVerdict {
        report: DesignVerifyReport {
            status,
            components,
            findings: findings.clone(),
        },
        findings,
        trace: (!traces.is_empty()).then(|| traces.join("\n\n")),
        transcripts,
    }
}

/// What the step persisted, for the stage record and the artifact map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedVerdict {
    /// Content address of the `design-verify-report.v1` document.
    pub report_ref: String,
    /// Content address of the revise-loop input — the findings and the
    /// verbatim counterexample trace — present iff the step refused.
    pub trace_ref: Option<String>,
    /// Content addresses of the checker transcripts, in check order — the
    /// evidence a PASS records on the program chain.
    pub transcript_refs: Vec<String>,
}

impl RecordedVerdict {
    /// Every content address the stage record names, report first.
    #[must_use]
    pub fn artifact_refs(&self) -> Vec<String> {
        let mut refs = vec![self.report_ref.clone()];
        refs.extend(self.transcript_refs.iter().cloned());
        refs.extend(self.trace_ref.clone());
        refs
    }
}

/// Persists a verdict's evidence into the content-addressed store.
pub async fn record_verdict(
    store: &ArtifactStore,
    verdict: &DesignVerdict,
) -> Result<RecordedVerdict, PlanningError> {
    let report_ref = put_json(store, &verdict.report.to_json()).await?;
    let mut transcript_refs = Vec::with_capacity(verdict.transcripts.len());
    for (_, transcript) in &verdict.transcripts {
        transcript_refs.push(put_bytes(store, transcript.as_bytes(), MEDIA_TYPE_PLAIN).await?);
    }
    // A refusal always produces revise-loop input: the findings, plus the
    // verbatim counterexample trace when the checker got far enough to
    // produce one. A declaration refusal (a missing `formal:` declaration,
    // an uncovered invariant) has findings but no trace, and must thread
    // into the same loop.
    let trace_ref = if verdict.proceeds() {
        None
    } else {
        let note = revise_instruction(&verdict.findings, verdict.trace.as_deref());
        Some(put_bytes(store, note.as_bytes(), MEDIA_TYPE_PLAIN).await?)
    };
    Ok(RecordedVerdict {
        report_ref,
        trace_ref,
        transcript_refs,
    })
}

/// The deterministic instruction a failed design-verify appends to the
/// architecture revise prompt: the findings, and — verbatim — the
/// counterexample trace the pinned checker produced. This is the only
/// place the trace reaches a model (the MAMBO-3-47 rejection-note
/// threading precedent); the artifact key is consumed by the revise stage
/// and never travels on to decomposition.
#[must_use]
pub fn revise_instruction(findings: &[String], trace: Option<&str>) -> String {
    let mut instruction = format!(
        "\n\nDESIGN VERIFY ({DESIGN_VERIFY_GATE}) REFUSED THE ACCEPTED ARCHITECTURE. A \
         deterministic model checker, not a reviewer, produced the findings below; revise the \
         architecture spec (and its `design-manifest.v1` block) until every one is answered. \
         Findings:\n"
    );
    for finding in findings {
        instruction.push_str("- ");
        instruction.push_str(finding);
        instruction.push('\n');
    }
    if let Some(trace) = trace {
        instruction.push_str(
            "\nCOUNTEREXAMPLE TRACE (verbatim checker output; the design contradiction is in \
             this behavior):\n",
        );
        instruction.push_str(trace);
        instruction.push('\n');
    }
    instruction
}

#[cfg(test)]
mod tests {
    use super::{
        CheckerOutcome, DesignChecker, PINNED_RUNNER, PinnedTlcChecker, VIOLATION_EXIT_CODE,
        evaluate, revise_instruction,
    };
    use crate::design_manifest::{
        ComponentSpec, ComponentStatus, RULE_CHECKER_UNAVAILABLE, RULE_NO_MANIFEST,
        RULE_PROPERTY_VIOLATED, RULE_UNCOVERED_INVARIANT, RULE_UNDECLARED_COMPONENT, ReportStatus,
    };
    use std::path::{Path, PathBuf};

    const TRACE: &str = "Error: Invariant NoDoubleSpend is violated.\n\
                         State 1: ledger = [a |-> 1]\n\
                         State 2: ledger = [a |-> 1, a |-> 1]\n";

    /// The MAMBO-3-51 host-tool convention: the checker's outcomes are
    /// scripted, so no Java runtime, no jar download and no TLC run is
    /// ever on `cargo test`'s execution path.
    struct ScriptedChecker {
        outcomes: Vec<Result<CheckerOutcome, String>>,
        calls: Vec<String>,
    }

    impl ScriptedChecker {
        fn holding() -> Self {
            Self {
                outcomes: vec![Ok(CheckerOutcome {
                    holds: true,
                    transcript: "Model checking completed. No error has been found.\n".to_owned(),
                })],
                calls: Vec::new(),
            }
        }
        fn violating() -> Self {
            Self {
                outcomes: vec![Ok(CheckerOutcome {
                    holds: false,
                    transcript: TRACE.to_owned(),
                })],
                calls: Vec::new(),
            }
        }
        fn unavailable() -> Self {
            Self {
                outcomes: vec![Err("java runtime not found on PATH".to_owned())],
                calls: Vec::new(),
            }
        }
        fn never() -> Self {
            Self {
                outcomes: Vec::new(),
                calls: Vec::new(),
            }
        }
    }

    impl DesignChecker for ScriptedChecker {
        fn check(
            &mut self,
            component: &str,
            _spec: &ComponentSpec,
        ) -> Result<CheckerOutcome, String> {
            self.calls.push(component.to_owned());
            assert!(
                !self.outcomes.is_empty(),
                "the scripted checker was invoked more often than the test scripted it"
            );
            self.outcomes.remove(0)
        }
    }

    pub(crate) fn spec_tla() -> String {
        "---- MODULE Ledger ----\n\
         \\* verifies INV-1\n\
         NoDoubleSpend == TRUE\n\
         ====\n"
            .to_owned()
    }

    fn architecture(components: serde_json::Value) -> String {
        format!(
            "# Architecture spec\n\n## Component Boundaries\n\n```design-manifest.v1\n{}\n```\n",
            serde_json::json!({
                "schema_version": "design-manifest.v1",
                "components": components,
            })
        )
    }

    fn required_architecture() -> String {
        architecture(serde_json::json!([{
            "name": "ledger",
            "formal": "required",
            "invariants": ["INV-1"],
            "spec": {
                "module": "Ledger",
                "tla": spec_tla(),
                "cfg": "SPECIFICATION Spec\nINVARIANT NoDoubleSpend\n",
            }
        }]))
    }

    fn prd() -> String {
        "# PRD\n\n## Requirements\n\n- P0: the ledger must settle.\n\n\
         Named invariants:\n\
         - INV-1: A payment is never settled twice. (from: P0: the ledger must settle.)\n"
            .to_owned()
    }

    /// AC1: a `formal: required` component whose properties all hold
    /// PASSes, and the transcript digest the chain records is the digest
    /// of the checker's own transcript.
    #[test]
    fn a_holding_spec_passes_and_records_its_transcript_digest() {
        let mut checker = ScriptedChecker::holding();
        let verdict = evaluate(&required_architecture(), &prd(), &mut checker);
        assert!(verdict.proceeds(), "{:?}", verdict.findings);
        assert_eq!(verdict.report.status, ReportStatus::Passed);
        assert_eq!(checker.calls, vec!["ledger".to_owned()]);
        let component = &verdict.report.components[0];
        assert_eq!(component.status, ComponentStatus::Checked);
        assert_eq!(component.properties, vec!["NoDoubleSpend".to_owned()]);
        assert_eq!(
            component.transcript_digest.as_deref(),
            Some(stage_runner::sha256_artifact_ref(verdict.transcripts[0].1.as_bytes()).as_str())
        );
        assert!(verdict.trace.is_none());
    }

    /// AC2 (machine half): a refuted property fails closed and carries the
    /// checker's verbatim counterexample trace into the revise
    /// instruction — and the instruction is the only place it appears.
    #[test]
    fn a_violated_property_fails_with_the_verbatim_counterexample() {
        let mut checker = ScriptedChecker::violating();
        let verdict = evaluate(&required_architecture(), &prd(), &mut checker);
        assert!(!verdict.proceeds());
        assert_eq!(verdict.report.status, ReportStatus::Failed);
        assert!(
            verdict.findings[0].starts_with(RULE_PROPERTY_VIOLATED),
            "{:?}",
            verdict.findings
        );
        let trace = verdict
            .trace
            .as_deref()
            .expect("a refutation carries a trace");
        assert!(trace.contains(TRACE), "the trace is verbatim:\n{trace}");
        let instruction = revise_instruction(&verdict.findings, Some(trace));
        assert!(instruction.contains(TRACE), "{instruction}");
        assert!(instruction.contains(RULE_PROPERTY_VIOLATED));
        // The report is evidence, not a prompt: it names the finding and
        // the transcript digest, never the trace bytes.
        let report = serde_json::to_string(&verdict.report.to_json()).expect("report serializes");
        assert!(
            !report.contains("State 2:"),
            "the trace never leaks into the recorded report: {report}"
        );
    }

    /// AC3: an uncovered behavioral `INV-` id, and a component with no
    /// formal-risk declaration, are both fail-closed findings that name
    /// what is wrong — decided *before* any checker run is spent.
    #[test]
    fn uncovered_and_undeclared_components_fail_closed_without_a_checker_run() {
        let uncovered = architecture(serde_json::json!([{
            "name": "ledger",
            "formal": "required",
            "invariants": ["INV-1", "INV-2"],
            "spec": {
                "module": "Ledger",
                "tla": spec_tla(),
                "cfg": "SPECIFICATION Spec\nINVARIANT NoDoubleSpend\n",
            }
        }]));
        let two_invariant_prd = format!(
            "{}- INV-2: A settled payment is never reversed. (from: P0: the ledger must settle.)\n",
            prd()
        );
        let mut checker = ScriptedChecker::never();
        let verdict = evaluate(&uncovered, &two_invariant_prd, &mut checker);
        assert!(!verdict.proceeds());
        assert!(
            verdict
                .findings
                .iter()
                .any(|finding| finding.starts_with(RULE_UNCOVERED_INVARIANT)
                    && finding.contains("INV-2")),
            "{:?}",
            verdict.findings
        );
        assert!(checker.calls.is_empty(), "no checker run is spent");

        let undeclared = architecture(serde_json::json!([{"name": "ledger"}]));
        let mut checker = ScriptedChecker::never();
        let verdict = evaluate(&undeclared, &prd(), &mut checker);
        assert!(
            verdict.findings[0].starts_with(RULE_UNDECLARED_COMPONENT)
                && verdict.findings[0].contains("ledger"),
            "{:?}",
            verdict.findings
        );
        assert_eq!(verdict.report.components[0].status, ComponentStatus::Failed);
        assert!(checker.calls.is_empty());

        // An architecture that declares nothing at all is refused the same
        // way: the step never infers a skip it was not told about.
        let mut checker = ScriptedChecker::never();
        let verdict = evaluate(
            "# Architecture\n\nNothing declared.\n",
            &prd(),
            &mut checker,
        );
        assert!(verdict.findings[0].starts_with(RULE_NO_MANIFEST));
        assert!(checker.calls.is_empty());
    }

    /// AC4: an all-`formal: none` program records the explicit skip with
    /// every justification, runs no checker, and proceeds.
    #[test]
    fn an_all_skipped_architecture_records_its_justifications_and_proceeds() {
        let skipped = architecture(serde_json::json!([
            {"name": "ui", "formal": "none", "justification": "stateless rendering only"},
            {"name": "docs", "formal": "none", "justification": "no runtime behavior"}
        ]));
        let mut checker = ScriptedChecker::never();
        let verdict = evaluate(&skipped, &prd(), &mut checker);
        assert!(verdict.proceeds());
        assert_eq!(verdict.report.status, ReportStatus::Skipped);
        assert!(checker.calls.is_empty(), "no checker runs for a skip");
        assert_eq!(
            verdict
                .report
                .components
                .iter()
                .map(|component| component.justification.clone().unwrap_or_default())
                .collect::<Vec<_>>(),
            vec![
                "stateless rendering only".to_owned(),
                "no runtime behavior".to_owned()
            ]
        );
        assert!(verdict.transcripts.is_empty());
    }

    /// A checker that cannot run to a verdict is a fail-closed finding,
    /// never a silent pass.
    #[test]
    fn an_unavailable_checker_fails_closed() {
        let mut checker = ScriptedChecker::unavailable();
        let verdict = evaluate(&required_architecture(), &prd(), &mut checker);
        assert!(!verdict.proceeds());
        assert!(
            verdict.findings[0].starts_with(RULE_CHECKER_UNAVAILABLE),
            "{:?}",
            verdict.findings
        );
        assert!(verdict.trace.is_none());
    }

    /// AC5: the production checker invokes the pinned MAMBO-3-54 runner
    /// and nothing else, and that runner shares one pinned-toolchain
    /// source with `scripts/tla-check.sh` — one jar, one digest, verified
    /// before every use. Pure assertions over the argv and the scripts'
    /// own bytes: nothing is executed here.
    #[test]
    fn the_production_checker_is_the_pinned_runner() {
        let root = repository_root();
        let checker = PinnedTlcChecker::new(&root);
        assert_eq!(
            checker.argv(Path::new("/tmp/spec"), "Ledger"),
            vec![
                root.join(PINNED_RUNNER).to_string_lossy().into_owned(),
                "/tmp/spec".to_owned(),
                "Ledger".to_owned(),
            ]
        );
        let runner = std::fs::read_to_string(checker.runner_path()).expect("the pinned runner");
        let shared = std::fs::read_to_string(root.join("scripts/lib/tla2tools.sh"))
            .expect("the shared pinned toolchain");
        let gate_d = std::fs::read_to_string(root.join("scripts/tla-check.sh"))
            .expect("the MAMBO-3-54 runner");
        for script in [&runner, &gate_d] {
            assert!(
                script.contains("scripts/lib/tla2tools.sh") || script.contains("lib/tla2tools.sh"),
                "every TLC entry point resolves the jar through the shared pin"
            );
            assert!(
                !script.contains("TLA2TOOLS_SHA256=\""),
                "the digest is pinned in exactly one place"
            );
        }
        assert!(
            shared.contains("TLA2TOOLS_SHA256=")
                && shared.contains("tla2tools_resolve")
                && shared.contains("java"),
            "the shared pin owns the digest, the fetch and the invocation"
        );
        assert!(
            runner.contains(&format!("exit {VIOLATION_EXIT_CODE}")),
            "the runner reserves its violation exit status"
        );
    }

    fn repository_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repository root")
    }

    /// An unbounded spec must not wedge the stage behind an immortal
    /// checker: the budget kills the runner's whole process group and
    /// reports "could not run to a verdict" with the bounding remedy. The
    /// runner here is a stand-in that sleeps far past the budget — no real
    /// TLC, no Java, nothing pipeline-flaky on `cargo test`'s path.
    #[test]
    fn the_checker_budget_fails_closed_on_an_unbounded_run() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = repository_root().join(".tmp").join(format!(
            "design-verify-budget-test-{}",
            uuid::Uuid::now_v7()
        ));
        let scripts = root.join("scripts");
        std::fs::create_dir_all(&scripts).expect("test workspace");
        let runner = scripts.join("design-verify.sh");
        std::fs::write(&runner, "#!/bin/sh\nsleep 60\n").expect("stand-in runner");
        std::fs::set_permissions(&runner, std::fs::Permissions::from_mode(0o755))
            .expect("executable stand-in");
        let mut checker =
            PinnedTlcChecker::new(&root).with_budget(std::time::Duration::from_millis(300));
        let started = std::time::Instant::now();
        let outcome = checker.check(
            "ledger",
            &crate::design_manifest::ComponentSpec {
                module: "Unbounded".to_owned(),
                tla: "---- MODULE Unbounded ----\n====".to_owned(),
                cfg: "SPECIFICATION Spec".to_owned(),
            },
        );
        let error = outcome.expect_err("an overrun is never a verdict");
        assert!(error.contains("budget"), "{error}");
        assert!(error.contains("state constraint"), "{error}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "the budget bounds the wall clock"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The incomplete-successor TLC failure carries the IF/THEN/ELSE
    /// precedence hint; other no-verdict failures stay verbatim.
    #[test]
    fn incomplete_successor_failures_carry_the_precedence_hint() {
        let hinted = super::no_verdict_detail(
            Some(1),
            "Error: Successor state is not completely specified by action Complete of the \
             next-state relation. The following variables are not assigned: head.",
        );
        assert!(hinted.contains("exited 1 without a verdict"), "{hinted}");
        assert!(hinted.contains("unparenthesized IF/THEN/ELSE"), "{hinted}");

        let plain = super::no_verdict_detail(Some(1), "Parsing or semantic analysis failed.");
        assert!(!plain.contains("IF/THEN/ELSE"), "{plain}");
    }
}
