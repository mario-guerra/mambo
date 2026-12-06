//! Deterministic commit-only member lint (gap #56).
//!
//! The execution plane's only stage output is a commit to the workspace
//! repository, so a planned member whose acceptance criteria require
//! operator-held artifacts, out-of-band approvals, or explicitly read-only
//! "discovery" work is unbuildable: the coding agent correctly refuses it at
//! execution time, after planning and dispatch money is already spent
//! (customer ticket MAMBO-10-01, execution request 01a23945, evidence
//! seq 228). This lint runs at plan time, immediately after the tickets
//! stage, so such plans die for cents instead.
//!
//! Design stance: high precision over recall. Every heuristic below matches
//! phrasing that is near-unambiguous evidence of a non-commit deliverable; a
//! missed pathological member still fails safe at execution admission, while
//! a false rejection of a good plan wastes a full planning run. Heuristics
//! are substring/phrase checks (case-insensitive) rather than a model call:
//! the gate must be deterministic and free.

use crate::execution::tickets::members;

/// One matched heuristic: the reason label and the exact text it matched.
struct Heuristic {
    /// Stable, greppable label naming the violated rule.
    reason: &'static str,
    /// Lowercase phrases; any one occurring in the member text is a match.
    phrases: &'static [&'static str],
    /// When true, a phrase occurrence whose same-clause continuation names a
    /// secrecy object (see [`SECRECY_OBJECTS`]) is credential hygiene, not a
    /// non-commit deliverable, and does not count as a match.
    exempt_secrecy_objects: bool,
}

/// Objects whose non-committal is credential hygiene rather than a forbidden
/// deliverable: "do not commit credentials" or "must not commit the API key"
/// instructs the member to keep secrets out of the workspace commit it still
/// has to make (MAMBO-10-01 planning run 01a239e9, evidence seq 232, was
/// falsely rejected over exactly this phrasing).
const SECRECY_OBJECTS: &[&str] = &[
    "credential",
    "secret",
    "api key",
    "key",
    "token",
    "password",
    ".env",
];

/// Objects whose non-committal demands a complete deliverable rather than
/// forbidding the commit: "do not commit a report-only or partial
/// implementation" instructs the member to commit the full implementation
/// (MAMBO-10-01 planning run 01a24c63, evidence seq 408, was falsely
/// rejected over exactly this phrasing).
const PARTIALITY_OBJECTS: &[&str] = &[
    "report-only",
    "partial",
    "incomplete",
    "placeholder",
    "unfinished",
];

/// The commit-only heuristics, each documented with the pathology it
/// targets. Phrases are matched case-insensitively against each member's
/// full text.
const HEURISTICS: &[Heuristic] = &[
    Heuristic {
        // Gap #56 verbatim: acceptance criteria demanding records only the
        // operator holds ("The required operator-held source records and
        // explicit operator approvals").
        reason: "operator-held artifact required",
        phrases: &["operator-held", "operator held artifact"],
        exempt_secrecy_objects: false,
    },
    Heuristic {
        // Deliverable is a report to a human instead of a commit.
        reason: "report-back deliverable",
        phrases: &[
            "report back to the operator",
            "report to the operator",
            "report its findings to the operator",
        ],
        exempt_secrecy_objects: false,
    },
    Heuristic {
        // Explicitly read-only discovery/analysis members.
        reason: "read-only member",
        phrases: &[
            "read-only discovery",
            "read-only analysis",
            "read-only investigation",
            "read-only audit",
            "read-only review",
            "read-only task",
            "read-only ticket",
            "read-only member",
            "read-only work",
            "this ticket is read-only",
            "this member is read-only",
        ],
        exempt_secrecy_objects: false,
    },
    Heuristic {
        // Members that forbid the only output the execution plane has.
        reason: "forbids commits",
        phrases: &[
            "without committing",
            "must not commit",
            "do not commit",
            "no commits are",
            "nothing is committed",
            "no files are created or modified",
            "do not modify any file",
            "do not modify the repository",
            "makes no changes to the repository",
        ],
        exempt_secrecy_objects: true,
    },
    Heuristic {
        // Acceptance gated on approvals or inputs delivered outside the
        // repository. Deliberately narrow: "approval" alone is common in
        // legitimate prose (for example describing an approval feature being
        // built), so only operator-coupled phrasings match.
        reason: "out-of-band approval or input required",
        phrases: &[
            "explicit operator approval",
            "explicit operator approvals",
            "approval from the operator",
            "operator sign-off",
            "operator signoff",
            "operator-provided",
            "operator-supplied",
            "out-of-band approval",
            "out-of-band artifact",
            "provided out-of-band",
            "delivered out-of-band",
        ],
        exempt_secrecy_objects: false,
    },
];

/// A single commit-only violation, rendered as one legible line naming the
/// offending member, the violated rule, and the exact matched phrase.
fn violation(member: &str, reason: &str, phrase: &str) -> String {
    format!("member {member}: {reason}: matched \"{phrase}\"")
}

/// True when every occurrence of `phrase` in `lowered` is followed, within
/// the same clause (up to `.`, `;`, or a newline), by a secrecy object or a
/// partiality object. Such occurrences prohibit committing a secret or a
/// degraded deliverable, not committing the work.
fn all_occurrences_exempt_scoped(lowered: &str, phrase: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = lowered[start..].find(phrase) {
        let after = start + pos + phrase.len();
        let clause_end = lowered[after..]
            .find(['.', ';', '\n'])
            .map_or(lowered.len(), |offset| after + offset);
        let clause = &lowered[after..clause_end];
        let exempt = SECRECY_OBJECTS
            .iter()
            .chain(PARTIALITY_OBJECTS)
            .any(|object| clause.contains(object));
        if !exempt {
            return false;
        }
        start = after;
    }
    true
}

fn scan(member: &str, text: &str, violations: &mut Vec<String>) {
    let lowered = text.to_lowercase();
    for heuristic in HEURISTICS {
        for phrase in heuristic.phrases {
            if lowered.contains(phrase) {
                if heuristic.exempt_secrecy_objects
                    && all_occurrences_exempt_scoped(&lowered, phrase)
                {
                    continue;
                }
                violations.push(violation(member, heuristic.reason, phrase));
                // One line per (member, heuristic) keeps the output legible
                // when a phrase repeats throughout a member.
                break;
            }
        }
    }
}

/// Lints a rendered tickets decomposition for commit-only violations.
///
/// When `parent` is known the N7a admission parser splits the document into
/// members so violations name the offending member id; otherwise the whole
/// document is scanned as one unit. Returns the (possibly empty) violation
/// list; an unparseable document returns no violations here because the N7a
/// grammar validation upstream already rejects it.
pub(crate) fn lint_decomposition(parent: Option<&str>, output: &str) -> Vec<String> {
    let mut violations = Vec::new();
    match parent.map(|p| members(p, output.as_bytes())) {
        Some(Ok(parsed)) => {
            for member in &parsed {
                let text = String::from_utf8_lossy(&member.bytes);
                scan(&member.id, &text, &mut violations);
            }
        }
        Some(Err(_)) | None => {
            scan("(decomposition)", output, &mut violations);
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decomposition(member_bodies: &[&str]) -> String {
        let mut doc = String::from("# LIB-1-01: parent decomposition\n\nPreamble.\n\n");
        for (index, body) in member_bodies.iter().enumerate() {
            doc.push_str(&format!(
                "# LIB-1-01-{:02}: member title\n\n{body}\n\n",
                index + 1
            ));
        }
        doc
    }

    #[test]
    fn gap_56_operator_held_phrasing_is_rejected() {
        // The exact pathology from MAMBO-10-01: acceptance criteria that
        // depend on records and approvals only the operator holds.
        let doc = decomposition(&[
            "Acceptance criteria:\n- The required operator-held source records \
             and explicit operator approvals are collected before work begins.",
        ]);
        let violations = lint_decomposition(Some("LIB-1-01"), &doc);
        assert_eq!(violations.len(), 2, "{violations:?}");
        assert!(violations[0].contains("LIB-1-01-01"));
        assert!(violations[0].contains("operator-held artifact required"));
        assert!(violations[1].contains("out-of-band approval or input required"));
    }

    #[test]
    fn read_only_discovery_member_is_rejected() {
        let doc = decomposition(&[
            "Implement the parser and commit it under src/.",
            "This is a read-only discovery ticket: inspect the live system and \
             report back to the operator. No commits are expected.",
        ]);
        let violations = lint_decomposition(Some("LIB-1-01"), &doc);
        assert_eq!(violations.len(), 3, "{violations:?}");
        for line in &violations {
            assert!(line.starts_with("member LIB-1-01-02:"), "{line}");
        }
        assert!(violations.iter().any(|v| v.contains("read-only member")));
        assert!(
            violations
                .iter()
                .any(|v| v.contains("report-back deliverable"))
        );
        assert!(violations.iter().any(|v| v.contains("forbids commits")));
    }

    #[test]
    fn clean_members_pass() {
        let doc = decomposition(&[
            "Implement the review-approval feature: add an approvals table and \
             commit the migration under migrations/.",
            "Investigate the flaky test, commit the findings as \
             docs/reports/flaky-test.md, then fix the race and commit the fix.",
            "Update README.md to document the read-only filesystem mount used \
             by the sandbox runtime.",
        ]);
        assert_eq!(
            lint_decomposition(Some("LIB-1-01"), &doc),
            Vec::<String>::new()
        );
    }

    #[test]
    fn credential_hygiene_commit_prohibitions_pass() {
        // The exact false positive from MAMBO-10-01 planning run 01a239e9
        // (evidence seq 232): secrecy hygiene is not a non-commit deliverable.
        let doc = decomposition(&[
            "Add a product-local `.gitignore` or equivalent product-contained \
             protection for `.env.local`; do not commit credentials.",
            "Mint ephemeral tokens server-side and must not commit the API key \
             anywhere in the repository.",
        ]);
        assert_eq!(
            lint_decomposition(Some("LIB-1-01"), &doc),
            Vec::<String>::new()
        );
    }

    #[test]
    fn commit_prohibition_without_secrecy_object_is_still_rejected() {
        // A secrecy-scoped occurrence does not excuse a separate blanket one.
        let doc = decomposition(&[
            "Do not commit credentials. Do not commit any changes; report back \
             to the operator.",
        ]);
        let violations = lint_decomposition(Some("LIB-1-01"), &doc);
        assert!(
            violations.iter().any(|v| v.contains("forbids commits")),
            "{violations:?}"
        );
    }

    #[test]
    fn partiality_scoped_commit_prohibition_is_exempt() {
        // Forbidding a degraded deliverable mandates a complete commit; it
        // does not forbid committing (planning run 01a24c63, seq 408).
        let doc = decomposition(&[
            "Create the complete product directory within the permitted \
             boundary. Do not commit a report-only or partial implementation.",
        ]);
        assert_eq!(
            lint_decomposition(Some("LIB-1-01"), &doc),
            Vec::<String>::new()
        );
    }

    #[test]
    fn unknown_parent_scans_the_whole_document() {
        let violations = lint_decomposition(None, "Deliverable: report back to the operator.");
        assert_eq!(violations.len(), 1);
        assert!(violations[0].starts_with("member (decomposition):"));
    }

    #[test]
    fn matching_is_case_insensitive() {
        let doc = decomposition(&["The required OPERATOR-HELD source records."]);
        let violations = lint_decomposition(Some("LIB-1-01"), &doc);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("operator-held"));
    }
}
