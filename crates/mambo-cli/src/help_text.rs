//! Static progressive-help prose for the CLI.

pub(crate) const ROOT_LONG_ABOUT: &str = "MAMBO control-plane command line for submitting work, inspecting runs, and performing governed operator actions.";

pub(crate) const ROOT_SHORT_FOOTER: &str =
    "Run 'mambo <command> --help' for detailed help and examples.";

pub(crate) const ROOT_LONG_FOOTER: &str = "Common flow:
  mambo submit <ticket.md>
  mambo runs
  mambo escalation list

Use 'mambo <command> --help' before a governed or destructive action.";

pub(crate) const PARENT_NAVIGATION_FOOTER: &str =
    "Run the listed command with '--help' for detailed options and examples.";

pub(crate) const ESCALATION_LONG_ABOUT: &str = "Inspect unresolved escalations or record an accountable human decision. Resolutions are governed actions appended to the evidence chain.";

pub(crate) const ESCALATION_LONG_FOOTER: &str = "Workflow:
  1. Inspect pending work:  mambo escalation list
  2. Inspect its timeline:  mambo runs show <request-id>
  3. Review exact syntax:    mambo escalation resolve --help

A resolution is identity-governed and appended to the evidence chain.";

pub(crate) const ESCALATION_RESOLVE_LONG_ABOUT: &str = "Accept or reject a request's latest escalation and append the accountable disposition to evidence. The asserted approver is a policy identity and does not authenticate the caller.";

pub(crate) const ESCALATION_RESOLVE_LONG_FOOTER: &str = r#"Examples (syntactically copyable, not immediately runnable):
  Replace the illustrative UUID with a live escalated request. Before running,
  create ./disposition.md as non-empty UTF-8 Markdown, configure database access,
  and ensure the asserted policy principal is authorized.

  REQUEST_ID=123e4567-e89b-12d3-a456-426614174000

  mambo escalation resolve "$REQUEST_ID" \
    --decision reject \
    --approver operator/mario-guerra \
    --disposition-file ./disposition.md \
    --summary "The defects require a corrected resubmission"

  mambo escalation resolve "$REQUEST_ID" \
    --decision accept \
    --approver operator/mario-guerra \
    --disposition-file ./disposition.md \
    --summary "The evidence resolves every reported defect"

Inspect the result:
  mambo runs show "$REQUEST_ID"
  mambo evidence "$REQUEST_ID""#;

pub(crate) const SUMMARY_LONG_HELP: &str = "The author's substantive one-line reason recorded in the evidence envelope. It must be 1-200 characters of plain text, contain no newline, say more than the ruling word, and be authored explicitly rather than derived from the disposition document.";

pub(crate) const REVIEW_LOOPS_LONG_HELP: &str = "Resume the same take at the fix stage with 1-3 additional review loops. Valid only with --decision accept for a review-gate escalation carrying the review-hold-exhaustion marker. One review-loop grant is allowed per request.";

pub(crate) const REVIEW_BUDGET_LONG_HELP: &str = "Rerun review after increasing that stage's turn and wall-clock limits by the fixed 1.5x factor, over the same pinned artifacts. Valid only with --decision accept for an escalated execution at the review gate caused by review-stage turn or wall-clock budget exhaustion (diagnostic markers BudgetTurnCap or BudgetWallTimeCap), not review-hold-exhaustion. One review-budget grant is allowed per request; it is mutually exclusive with --grant-review-loops and --answer-clarifications. If the enlarged review stops on budget again, it escalates and is not grantable again.";

pub(crate) const ANSWER_CLARIFICATIONS_LONG_HELP: &str = "Treat the disposition as answers and resume the same planning run at revision against a fresh checkout pin. Valid only with --decision accept for an escalation at the critique gate carrying the needs-clarification diagnosis. One clarification-answer round is allowed per request.";
