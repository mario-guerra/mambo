//! MAMBO-5-08 §2.3 — the re-arm eligibility decision tree, as code.
//!
//! The operational folklore this encodes (gaps #62, #85, and #93,
//! SALSA-3-39) lives in exactly two places that cannot drift apart: this
//! module and the `get_escalation` tool description in [`crate::catalog`]. The
//! taxonomy parse mirrors `mambo-cli`'s re-arm guard
//! (`environment_defect_class` in `crates/mambo-cli/src/execute.rs`):
//! the engine writes defects as `stage-failure (<taxonomy>): <detail>`
//! and the taxonomy token compares case-insensitively because some
//! wiring fallbacks lowercase it.

use serde::Serialize;

/// The pre-test gates a completed patch can resume past (SALSA-3-39's
/// `RESUMABLE_GATES`, mirrored verbatim: `code`, `review`, `fix`; the
/// `test` gate is deliberately absent so accept/resume cannot loop).
pub const RESUMABLE_GATES: [&str; 3] = ["code", "review", "fix"];

/// One computed re-arm verdict: the action an operator may take and the
/// one-line reason the decision tree produced it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RearmEligibility {
    /// `retry` | `accept-resume` | `resubmit-only` | `none`.
    pub action: &'static str,
    pub reason: String,
}

/// The `<taxonomy>` token of one engine defect string
/// (`stage-failure (<taxonomy>): <detail>`), or `None` when the string
/// does not carry the engine grammar.
#[must_use]
pub fn defect_taxonomy(defect: &str) -> Option<&str> {
    defect
        .strip_prefix("stage-failure (")
        .and_then(|rest| rest.split_once(')'))
        .map(|(taxonomy, _)| taxonomy)
}

/// Whether a taxonomy token names an environment (Tooling) fault —
/// the ONLY class `mambo execute --retry` re-arms (gap #62).
fn is_tooling(taxonomy: &str) -> bool {
    taxonomy.eq_ignore_ascii_case("tooling")
}

/// Whether a taxonomy token names a budget stop (`BudgetAdmissionRefused`,
/// `BudgetTurnCap`, `BudgetDailyCeiling`, …). An EXCLUSIVELY budget-class
/// defect set re-arms once the exhausted stage's budget is verifiably
/// raised (gap #93); a budget stop MIXED with non-budget defects is still
/// never re-armable (gap #85): there a spend ceiling is policy, not a
/// transient fault.
fn is_budget(taxonomy: &str) -> bool {
    taxonomy.to_ascii_lowercase().starts_with("budget")
}

/// The decision tree (MAMBO-5-08 §2.3), evaluated over durable facts only:
/// the escalation gate, its defect strings, and whether a completed
/// patch-producing operation exists for the run.
///
/// Precedence, first match wins:
///
/// 1. **retry** — defects exist and every one is the literal `Tooling`
///    taxonomy (gap #62). Anything mixed refuses: model/content defects
///    need a new plan, not a re-dispatch.
/// 2. **retry** — defects exist and every one is a budget stop (gap #93):
///    after an accountable REJECT, `--retry` re-arms the plan once the
///    exhausted stage's contract budget is verifiably raised — the retry
///    dispatch itself enforces the raise and refuses otherwise.
/// 3. **resubmit-only** — a budget stop mixed with non-budget defects
///    (gap #85): the non-budget half needs a new plan, not a raise.
/// 4. **accept-resume** — the gate is pre-test (`code`/`review`/`fix`)
///    and a completed patch operation exists (SALSA-3-39).
/// 5. **none** — nothing applies; the run needs a human disposition and
///    a resubmission decision.
#[must_use]
pub fn decide(gate: &str, defects: &[String], completed_patch: bool) -> RearmEligibility {
    let taxonomies: Vec<Option<&str>> = defects.iter().map(|d| defect_taxonomy(d)).collect();
    if !defects.is_empty()
        && taxonomies
            .iter()
            .all(|taxonomy| taxonomy.is_some_and(is_tooling))
    {
        return RearmEligibility {
            action: "retry",
            reason: "every defect is a stage-failure (Tooling) environment fault; after an \
                     accountable REJECT disposition, `mambo execute <planning-id> --retry` \
                     re-arms the plan (gap #62)"
                .to_owned(),
        };
    }
    if !defects.is_empty()
        && taxonomies
            .iter()
            .all(|taxonomy| taxonomy.is_some_and(is_budget))
    {
        return RearmEligibility {
            action: "retry",
            reason: "every defect is a budget-class stop; after an accountable REJECT \
                     disposition, raise the exhausted stage's budget in its stage contract, \
                     then `mambo execute <planning-id> --retry` re-arms the plan — the retry \
                     verifies the raise and refuses without it (gap #93)"
                .to_owned(),
        };
    }
    if taxonomies
        .iter()
        .any(|taxonomy| taxonomy.is_some_and(is_budget))
    {
        return RearmEligibility {
            action: "resubmit-only",
            reason: "a budget refusal is never re-armable (gap #85): spend ceilings are \
                     policy, not transient faults; resolve with REJECT and resubmit the ticket"
                .to_owned(),
        };
    }
    if RESUMABLE_GATES.contains(&gate) && completed_patch {
        return RearmEligibility {
            action: "accept-resume",
            reason: format!(
                "pre-test `{gate}` escalation with a completed candidate patch: an \
                 accountable ACCEPT disposition resumes at the deterministic test stage over \
                 the recorded patch (SALSA-3-39)"
            ),
        };
    }
    RearmEligibility {
        action: "none",
        reason: "no re-arm path applies: defects are not exclusively Tooling (gap #62), none \
                 is a budget stop (gap #85), and no completed pre-test patch exists to resume \
                 (SALSA-3-39); a human disposition plus ticket resubmission is the only path"
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_owned()
    }

    #[test]
    fn taxonomy_parse_mirrors_the_engine_grammar() {
        assert_eq!(
            defect_taxonomy("stage-failure (Tooling): sandbox image missing"),
            Some("Tooling")
        );
        assert_eq!(
            defect_taxonomy("stage-failure (BudgetTurnCap): turn cap reached"),
            Some("BudgetTurnCap")
        );
        assert_eq!(defect_taxonomy("free-form defect"), None);
    }

    #[test]
    fn literal_tooling_defects_are_retry() {
        let verdict = decide(
            "code",
            &[s("stage-failure (Tooling): sandbox image missing")],
            false,
        );
        assert_eq!(verdict.action, "retry");
        assert!(verdict.reason.contains("gap #62"), "{}", verdict.reason);
    }

    #[test]
    fn lowercased_tooling_token_still_counts_as_tooling() {
        let verdict = decide("fix", &[s("stage-failure (tooling): runner lost")], false);
        assert_eq!(verdict.action, "retry");
    }

    /// Gap #93: an EXCLUSIVELY budget-class defect set is retry-eligible —
    /// the reason names the raise precondition that the dispatch itself
    /// enforces. Takes precedence over accept-resume even with a patch:
    /// the plan survives a budget death whole.
    #[test]
    fn exclusively_budget_defects_are_retry_after_a_raise() {
        let verdict = decide(
            "review",
            &[s(
                "stage-failure (BudgetTurnCap): review exhausted its turn cap",
            )],
            true,
        );
        assert_eq!(verdict.action, "retry");
        assert!(verdict.reason.contains("gap #93"), "{}", verdict.reason);
        assert!(verdict.reason.contains("raise"), "{}", verdict.reason);
    }

    #[test]
    fn daily_ceiling_defects_take_the_budget_retry_lane() {
        let verdict = decide(
            "code",
            &[s(
                "stage-failure (BudgetDailyCeiling): daily ceiling reached",
            )],
            false,
        );
        assert_eq!(verdict.action, "retry");
        assert!(verdict.reason.contains("gap #93"), "{}", verdict.reason);
    }

    /// Gap #85 survives for MIXED sets: a budget stop alongside any
    /// non-budget defect keeps today's resubmit-only verdict with the
    /// pre-existing reason bytes.
    #[test]
    fn mixed_budget_and_non_budget_defects_stay_resubmit_only() {
        let verdict = decide(
            "code",
            &[
                s("stage-failure (BudgetTurnCap): turn cap reached"),
                s("stage-failure (ModelOutput): malformed verdict"),
            ],
            true,
        );
        assert_eq!(verdict.action, "resubmit-only");
        assert_eq!(
            verdict.reason,
            "a budget refusal is never re-armable (gap #85): spend ceilings are policy, not \
             transient faults; resolve with REJECT and resubmit the ticket"
        );
    }

    #[test]
    fn pre_test_gate_with_completed_patch_is_accept_resume() {
        let verdict = decide(
            "review",
            &[s(
                "stage-failure (ModelOutput): review found blocking defects",
            )],
            true,
        );
        assert_eq!(verdict.action, "accept-resume");
        assert!(verdict.reason.contains("SALSA-3-39"), "{}", verdict.reason);
    }

    #[test]
    fn test_gate_never_resumes() {
        let verdict = decide(
            "test",
            &[s("stage-failure (ModelOutput): tests failed")],
            true,
        );
        assert_eq!(verdict.action, "none");
    }

    #[test]
    fn mixed_tooling_and_model_defects_do_not_retry() {
        let verdict = decide(
            "code",
            &[
                s("stage-failure (Tooling): runner lost"),
                s("stage-failure (ModelOutput): malformed verdict"),
            ],
            false,
        );
        assert_eq!(verdict.action, "none");
    }

    #[test]
    fn empty_defects_never_retry() {
        let verdict = decide("code", &[], false);
        assert_eq!(verdict.action, "none");
    }
}
