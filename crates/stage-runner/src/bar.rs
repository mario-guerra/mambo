//! MAMBO-V2-03: the bar runner's pure logic — QA-class clause identity,
//! the `bar-met` verify-receipt conjunct, the attempt-scoped per-clause
//! measure grammar, the determinism (divergence) duty, and the
//! continuity-ledger document (execution-v2 spec §4, §5.3, §8, §9).
//!
//! Everything here is deterministic and side-effect free; the test-stage
//! lifecycle in [`crate::execution`] supplies observations and persists
//! the artifacts. Stage records stay closed: every value this module
//! produces for the envelope is a flat `key=value` measure string.

use std::collections::BTreeMap;

/// The verify stage's report artifact name, as it appears in the
/// deterministic-check detail grammar (`verify-report.v1=<digest>`).
/// Mirrors the orchestration-side constant; the dependency direction is
/// orchestration → stage-runner, so the grammar is restated here.
const VERIFY_REPORT_ARTIFACT: &str = "verify-report.v1";

/// Deterministic-check name prefix of a verify round on the envelope.
const VERIFY_CHECK_PREFIX: &str = "verify:attempt:";

/// Name of the CAS-persisted continuity ledger artifact (spec §8): the
/// large values ride the CAS; the envelope measure carries the digest.
pub const CONTINUITY_LEDGER_ARTIFACT: &str = "continuity-ledger.v1";

/// Upper bound on declared per-clause retries (spec §5.3: "bounded
/// retries (≤ 2)").
pub const MAX_CLAUSE_RETRIES: u8 = 2;

/// QA-class clause classes executed by the bar runner (spec §4). The
/// `dod` class is deliberately absent: DoD clauses execute in the verify
/// stage, never inside the QA bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClauseClass {
    Functional,
    Invariant,
    Evidence,
}

impl ClauseClass {
    /// Parse the artifact spelling fail-closed.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "functional" => Ok(Self::Functional),
            "invariant" => Ok(Self::Invariant),
            "evidence" => Ok(Self::Evidence),
            other => Err(format!(
                "clause class must be functional, invariant, or evidence \
                 (dod executes in verify, never in the QA bar), got {other:?}"
            )),
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Functional => "functional",
            Self::Invariant => "invariant",
            Self::Evidence => "evidence",
        }
    }
}

/// One QA-class bar clause bound to a deterministic command: its stable
/// id (rides the measure key), class, and declared retry budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarClause {
    pub id: String,
    pub class: ClauseClass,
    pub retries: u8,
}

/// Whether a clause id is safe inside the measure grammar
/// `bar.clause.<id>:test-attempt-<N>=...`: non-empty, at most 64 bytes,
/// lowercase ASCII alphanumerics plus `-`, `_`, `.` only — no separator
/// characters that would make the flat measure string ambiguous.
#[must_use]
pub fn well_formed_clause_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.'))
}

/// One deterministic check from the session's evidence envelope, as the
/// caller observed it. The bar runner only interprets `verify:attempt:<N>`
/// entries; everything else is ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyCheck {
    pub name: String,
    pub passed: bool,
    pub detail: Option<String>,
}

/// Caller-supplied session context for one QA round of the bar runner.
/// Everything is optional-by-default: a default context yields the
/// fail-closed posture (no verify receipt ⇒ bar-met is false) without
/// affecting legacy (clause-less) test commands at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarContext {
    /// 1-based QA round this dispatch is; scopes every measure key.
    pub test_attempt: u32,
    /// The envelope's deterministic checks; the receipt conjunct reads
    /// the highest `verify:attempt:<N>` entry.
    pub verify_checks: Vec<VerifyCheck>,
    /// Per-clause outcome values recorded by a prior run over identical
    /// inputs (`pass(retries=R)` / `fail(retries=R)`), for the
    /// determinism duty. Empty when no identical prior run exists.
    pub prior_clause_outcomes: BTreeMap<String, String>,
    /// The session's publication branch, carried into the continuity
    /// ledger (spec §8) so a parked session resumes without loss.
    pub publication_branch: Option<String>,
}

impl Default for BarContext {
    fn default() -> Self {
        Self {
            test_attempt: 1,
            verify_checks: Vec::new(),
            prior_clause_outcomes: BTreeMap::new(),
            publication_branch: None,
        }
    }
}

/// Final outcome of one clause after its bounded retries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClauseOutcome {
    pub clause: BarClause,
    pub passed: bool,
    /// Retries actually consumed (0 when the first run decided).
    pub retries_used: u32,
}

impl ClauseOutcome {
    /// A pass that consumed at least one retry — flagged, never hidden.
    #[must_use]
    pub fn retried_pass(&self) -> bool {
        self.passed && self.retries_used > 0
    }

    /// The measure value: `pass(retries=R)` / `fail(retries=R)`.
    #[must_use]
    pub fn outcome_value(&self) -> String {
        format!(
            "{}(retries={})",
            if self.passed { "pass" } else { "fail" },
            self.retries_used
        )
    }

    /// The attempt-scoped envelope measure, exact grammar:
    /// `bar.clause.<id>:test-attempt-<N>=pass|fail(retries=R)`.
    #[must_use]
    pub fn measure(&self, attempt: u32) -> String {
        format!(
            "bar.clause.{}:test-attempt-{attempt}={}",
            self.clause.id,
            self.outcome_value()
        )
    }
}

/// Whether a digest string is well-formed `sha256:<64 lowercase hex>`.
#[must_use]
pub fn well_formed_digest(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Parses the verify-check detail grammar fail-closed:
/// `verify-report.v1=<digest>[,patch=<digest>]`. The pre-v2 single-field
/// form parses (resume of old records must not break) but carries no
/// patch digest — [`verify_receipt_conjunct`] refuses it for bar-met.
/// The detail splits on the FIRST comma; any extension field must be
/// exactly `patch=<well-formed digest>`. Mirrors the orchestration-side
/// parser semantics exactly.
pub fn parse_verify_detail(detail: &str) -> Result<(String, Option<String>), String> {
    let rest = detail
        .strip_prefix(&format!("{VERIFY_REPORT_ARTIFACT}="))
        .ok_or_else(|| {
            format!("verify detail does not start with {VERIFY_REPORT_ARTIFACT}=: {detail}")
        })?;
    let (report, patch) = match rest.split_once(',') {
        None => (rest, None),
        Some((report, tail)) => {
            let patch = tail.strip_prefix("patch=").ok_or_else(|| {
                format!("verify detail carries an unrecognized field after the report: {tail}")
            })?;
            if !well_formed_digest(patch) {
                return Err(format!(
                    "verify detail carries a malformed patch digest: {patch}"
                ));
            }
            (report, Some(patch.to_owned()))
        }
    };
    if !well_formed_digest(report) {
        return Err(format!(
            "verify detail carries a malformed report digest: {report}"
        ));
    }
    Ok((report.to_owned(), patch))
}

/// The verify-receipt conjunct of `bar-met` (spec §5.3): a PASSING verify
/// record must exist whose `patch=<digest>` detail field matches the
/// candidate tree under test. Fail-closed in every direction — no verify
/// record, a failing latest round, a missing or malformed detail, a
/// pre-v2 single-field receipt (no patch digest), or a digest mismatch
/// all refuse with the exact reason. Returns the receipt's verify-report
/// digest on success.
pub fn verify_receipt_conjunct(
    checks: &[VerifyCheck],
    candidate_patch_digest: &str,
) -> Result<String, String> {
    let mut latest: Option<(u32, &VerifyCheck)> = None;
    for check in checks {
        let Some(attempt) = check
            .name
            .strip_prefix(VERIFY_CHECK_PREFIX)
            .and_then(|suffix| suffix.parse::<u32>().ok())
        else {
            continue;
        };
        if latest
            .as_ref()
            .is_none_or(|(highest, _)| attempt > *highest)
        {
            latest = Some((attempt, check));
        }
    }
    let Some((attempt, check)) = latest else {
        return Err(
            "no verify:attempt:<N> record exists; bar-met requires a passing \
             verify receipt for the candidate tree"
                .to_owned(),
        );
    };
    if !check.passed {
        return Err(format!(
            "the latest verify round (attempt {attempt}) did not pass; bar-met \
             requires a passing verify receipt"
        ));
    }
    let detail = check.detail.as_deref().ok_or_else(|| {
        format!(
            "verify round {attempt} passed but records no receipt detail; \
             bar-met refuses without the patch digest"
        )
    })?;
    let (report, patch) =
        parse_verify_detail(detail).map_err(|error| format!("verify round {attempt}: {error}"))?;
    let Some(patch) = patch else {
        return Err(format!(
            "verify round {attempt} carries the pre-v2 single-field receipt \
             (no patch digest); it cannot prove which tree was verified, so \
             bar-met refuses"
        ));
    };
    if patch != candidate_patch_digest {
        return Err(format!(
            "verify round {attempt} receipt is for patch {patch}, not the \
             candidate under test {candidate_patch_digest}"
        ));
    }
    Ok(report)
}

/// The determinism duty (spec §5.3): identical inputs re-run must
/// reproduce per-clause outcomes, or the divergence is itself recorded.
/// Compares the caller-supplied prior outcome values against this run's;
/// clauses with no prior record are not divergence. Returns one
/// attempt-scoped `bar.divergence` measure per diverged clause.
#[must_use]
pub fn divergence_measures(
    attempt: u32,
    prior: &BTreeMap<String, String>,
    outcomes: &[ClauseOutcome],
) -> Vec<String> {
    let mut measures = Vec::new();
    for outcome in outcomes {
        let Some(previous) = prior.get(&outcome.clause.id) else {
            continue;
        };
        let now = outcome.outcome_value();
        if previous != &now {
            measures.push(format!(
                "bar.divergence:test-attempt-{attempt}={}:prior={previous},now={now}",
                outcome.clause.id
            ));
        }
    }
    measures
}

/// The attempt-scoped envelope measure carrying the continuity ledger's
/// CAS digest: `continuity.ledger:test-attempt-<N>=<digest>`.
#[must_use]
pub fn continuity_ledger_measure(attempt: u32, digest: &str) -> String {
    format!("continuity.ledger:test-attempt-{attempt}={digest}")
}

/// The continuity-ledger document (spec §8): per-clause state, the
/// publication branch, and the probe inventory digests, so a parked
/// session resumes without evidence loss. Large values live here in the
/// CAS; the envelope measure carries only this document's digest.
#[must_use]
pub fn continuity_ledger_json(
    attempt: u32,
    bar_met: bool,
    verify_receipt: &Result<String, String>,
    publication_branch: Option<&str>,
    probe_inventory: &BTreeMap<String, String>,
    outcomes: &[ClauseOutcome],
    divergence: &[String],
) -> serde_json::Value {
    let clauses: Vec<serde_json::Value> = outcomes
        .iter()
        .map(|outcome| {
            serde_json::json!({
                "id": outcome.clause.id,
                "class": outcome.clause.class.as_str(),
                "outcome": outcome.outcome_value(),
                "retries_declared": outcome.clause.retries,
                "retries_used": outcome.retries_used,
                "retried_pass": outcome.retried_pass(),
            })
        })
        .collect();
    let receipt = match verify_receipt {
        Ok(report) => serde_json::json!({"satisfied": true, "report": report}),
        Err(reason) => serde_json::json!({"satisfied": false, "reason": reason}),
    };
    serde_json::json!({
        "schema_version": CONTINUITY_LEDGER_ARTIFACT,
        "stage": "test",
        "test_attempt": attempt,
        "bar_met": bar_met,
        "verify_receipt": receipt,
        "publication_branch": publication_branch,
        "probe_inventory": probe_inventory,
        "clauses": clauses,
        "divergence": divergence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(fill: char) -> String {
        format!(
            "sha256:{}",
            std::iter::repeat_n(fill, 64).collect::<String>()
        )
    }

    fn clause(id: &str, retries: u8) -> BarClause {
        BarClause {
            id: id.to_owned(),
            class: ClauseClass::Functional,
            retries,
        }
    }

    fn outcome(id: &str, passed: bool, retries_used: u32) -> ClauseOutcome {
        ClauseOutcome {
            clause: clause(id, MAX_CLAUSE_RETRIES),
            passed,
            retries_used,
        }
    }

    #[test]
    fn verify_detail_parses_both_forms_and_refuses_malformations() {
        let report = digest('a');
        let patch = digest('b');
        assert_eq!(
            parse_verify_detail(&format!("verify-report.v1={report},patch={patch}")),
            Ok((report.clone(), Some(patch.clone())))
        );
        // Pre-v2 single-field form parses (resume compatibility) …
        assert_eq!(
            parse_verify_detail(&format!("verify-report.v1={report}")),
            Ok((report.clone(), None))
        );
        // … and every malformation refuses rather than degrading.
        for bad in [
            format!("verify-report.v2={report}"),
            format!("verify-report.v1={report},tree={patch}"),
            format!("verify-report.v1={report},patch=sha256:short"),
            format!("verify-report.v1=not-a-digest,patch={patch}"),
            format!("verify-report.v1={report},patch={patch},extra=1"),
        ] {
            assert!(parse_verify_detail(&bad).is_err(), "accepted: {bad}");
        }
    }

    #[test]
    fn receipt_conjunct_requires_passing_matching_two_field_receipt() {
        let report = digest('a');
        let patch = digest('b');
        let two_field = format!("verify-report.v1={report},patch={patch}");
        let check = |name: &str, passed: bool, detail: Option<String>| VerifyCheck {
            name: name.to_owned(),
            passed,
            detail,
        };
        // Happy path: highest verify attempt passed with a matching patch.
        assert_eq!(
            verify_receipt_conjunct(
                &[
                    check("product:candidate", true, None),
                    check("verify:attempt:1", true, Some(two_field.clone())),
                ],
                &patch,
            ),
            Ok(report.clone())
        );
        // No verify record at all.
        assert!(
            verify_receipt_conjunct(&[check("product:candidate", true, None)], &patch).is_err()
        );
        // The HIGHEST round governs: a later failing round refuses even
        // though an earlier round passed with a matching receipt.
        assert!(
            verify_receipt_conjunct(
                &[
                    check("verify:attempt:1", true, Some(two_field.clone())),
                    check("verify:attempt:2", false, Some(two_field.clone())),
                ],
                &patch,
            )
            .is_err()
        );
        // Pre-v2 single-field receipt does NOT satisfy the conjunct.
        let single = format!("verify-report.v1={report}");
        assert!(
            verify_receipt_conjunct(&[check("verify:attempt:1", true, Some(single))], &patch)
                .is_err()
        );
        // Patch digest mismatch refuses.
        assert!(
            verify_receipt_conjunct(
                &[check("verify:attempt:1", true, Some(two_field.clone()))],
                &digest('c'),
            )
            .is_err()
        );
        // Missing or malformed detail refuses.
        assert!(verify_receipt_conjunct(&[check("verify:attempt:1", true, None)], &patch).is_err());
        assert!(
            verify_receipt_conjunct(
                &[check("verify:attempt:1", true, Some("garbage".to_owned()))],
                &patch,
            )
            .is_err()
        );
    }

    #[test]
    fn clause_measures_render_the_exact_grammar() {
        assert_eq!(
            outcome("boot-flow", true, 0).measure(1),
            "bar.clause.boot-flow:test-attempt-1=pass(retries=0)"
        );
        assert_eq!(
            outcome("suite", true, 1).measure(3),
            "bar.clause.suite:test-attempt-3=pass(retries=1)"
        );
        assert_eq!(
            outcome("invariant.x", false, 2).measure(2),
            "bar.clause.invariant.x:test-attempt-2=fail(retries=2)"
        );
        assert!(outcome("suite", true, 1).retried_pass());
        assert!(!outcome("suite", true, 0).retried_pass());
        assert!(!outcome("suite", false, 2).retried_pass());
    }

    #[test]
    fn divergence_recorded_only_for_changed_prior_outcomes() {
        let prior = BTreeMap::from([
            ("stable".to_owned(), "pass(retries=0)".to_owned()),
            ("flaky".to_owned(), "fail(retries=0)".to_owned()),
        ]);
        let outcomes = [
            outcome("stable", true, 0),
            outcome("flaky", true, 0),
            outcome("new-clause", true, 0),
        ];
        assert_eq!(
            divergence_measures(2, &prior, &outcomes),
            vec![
                "bar.divergence:test-attempt-2=flaky:prior=fail(retries=0),now=pass(retries=0)"
                    .to_owned()
            ]
        );
        assert!(divergence_measures(2, &BTreeMap::new(), &outcomes).is_empty());
    }

    #[test]
    fn clause_id_grammar_is_measure_safe() {
        assert!(well_formed_clause_id("boot-flow.v2_a"));
        for bad in ["", "Upper", "has space", "colon:bad", "eq=bad", "comma,bad"] {
            assert!(!well_formed_clause_id(bad), "accepted: {bad:?}");
        }
        assert!(!well_formed_clause_id(&"x".repeat(65)));
    }
}
