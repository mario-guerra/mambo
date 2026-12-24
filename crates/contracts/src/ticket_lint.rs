//! Deterministic, offline lint for ticket files (SALSA-3-10).
//!
//! The canonical authority is `docs/operations/ticket-template.md`:
//! every rule in [`RULES`] enforces exactly one MUST/MUST NOT sentence
//! of that template, tagged there with the same stable rule id. The
//! lint is pure text-in/diagnostics-out — no IO, no network, no
//! database, no environment reads, no subprocess, no model — so both
//! the `mambo ticket lint` CLI and the intake service (SALSA-3-11) can
//! call [`lint_ticket`] in-process on ticket content they obtained
//! themselves.

/// One violation of the canonical ticket template.
///
/// Carries everything a caller needs to render an actionable
/// diagnostic: the stable rule id, a 1-based location, what is wrong,
/// and what to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Stable rule id, e.g. `"TKT008"`.
    pub rule: &'static str,
    /// 1-based line; 1 for whole-file findings.
    pub line: usize,
    /// 1-based character column; 1 unless a narrower span is known.
    pub column: usize,
    /// What is wrong, specific to this finding.
    pub message: String,
    /// What to change, in the template's own terminology.
    pub remedy: &'static str,
}

/// A location-bearing finding produced by one rule's check function;
/// [`lint_ticket`] attaches the owning rule's id and remedy.
struct Finding {
    line: usize,
    column: usize,
    message: String,
}

impl Finding {
    fn new(line: usize, column: usize, message: String) -> Self {
        Self {
            line,
            column,
            message,
        }
    }

    /// A whole-file finding anchored at 1:1.
    fn whole_file(message: String) -> Self {
        Self::new(1, 1, message)
    }
}

/// One mechanically checked, normative template rule.
pub struct Rule {
    /// Stable rule id (`TKT001`…); never renumbered.
    pub id: &'static str,
    /// The template's normative sentence this rule enforces.
    pub requirement: &'static str,
    /// The remedy attached to every violation of this rule.
    pub remedy: &'static str,
    check: fn(&TicketSource) -> Vec<Finding>,
}

/// The closed status vocabulary (template rule TKT003).
pub const STATUS_VOCABULARY: [&str; 7] = [
    "PROPOSED", "PLANNED", "PARKED", "BLOCKED", "BUILDING", "MERGED", "CUT",
];

/// Required level-2 sections in their mandatory relative order
/// (template rules TKT006/TKT007).
pub const REQUIRED_SECTIONS: [&str; 5] = [
    "Why",
    "Required change",
    "Acceptance criteria",
    "Out of scope",
    "Permitted new dependencies",
];

/// TKT012 applies only to tickets whose numeric phase in the TKT001
/// title is this value or greater: phases 1–6 predate the rule and are
/// immutable recorded history (the template states the same cutoff).
pub const LIVE_SEAMS_PHASE_CUTOFF: u64 = 7;

/// The TKT012 section name.
pub const LIVE_SEAMS_SECTION: &str = "Live seams";

/// TKT013 applies under the same deterministic title-phase cutoff as
/// TKT012: phases 1–6 predate the rule and are immutable recorded
/// history (the template states the same cutoff).
pub const QUANT_PROVENANCE_PHASE_CUTOFF: u64 = LIVE_SEAMS_PHASE_CUTOFF;

/// The TKT013 keyword list: a standalone number in the same sentence
/// as one of these (case-insensitive whole words) is an enforced-limit
/// candidate (the template states the same list).
pub const QUANT_LIMIT_KEYWORDS: [&str; 7] = [
    "cap", "ceiling", "cutoff", "limit", "budget", "timeout", "max",
];

/// The TKT014 marker line (MAMBO-3-50): opens the optional
/// authorized-test-removals block. The block is the single human escape
/// hatch the verify stage's test-inventory guard honors, so its shape is
/// lint-enforced at intake and parsed identically by the guard
/// ([`authorized_test_removals`]).
pub const AUTHORIZED_TEST_REMOVALS_MARKER: &str = "Authorized test removals:";

/// The TKT015 marker line (MAMBO-3-50): opens the optional
/// deliverable-paths block. Every declared path must map to exactly one
/// registered verification profile ([`profile_for_deliverable_path`],
/// ADR-0013 item 7); the verify stage's suppression guard honors declared
/// paths as the only authorization for touching the verification surface.
pub const DELIVERABLE_PATHS_MARKER: &str = "Deliverable paths:";

/// The TKT016 marker line (MAMBO-3-51): opens the optional
/// mutation-policy block. Each scope entry names a repo-relative `.rs`
/// path (optionally `::function`) inside the ticket's declared
/// deliverable paths in which zero surviving mutants are accepted; one
/// optional `wall-time bound: <N>s — <provenance>` entry bounds each
/// scope run. The verify stage's mutation plane honors only entries this
/// lint accepts ([`mutation_policy`]).
pub const MUTATION_POLICY_MARKER: &str = "Mutation policy:";

/// Prefix of the single optional wall-time bound entry inside a
/// `Mutation policy:` block (MAMBO-3-51).
pub const MUTATION_BOUND_PREFIX: &str = "wall-time bound: ";

/// The TKT017 marker line (MAMBO-3-55): opens the optional harness-spec
/// block. Each entry names one executable specification file shipped as
/// the `harness-spec.v1` planning artifact — a test file authored BEFORE
/// the code stage, materialized into the take's workspace at that path,
/// and hash-pinned by the verify stage. Tickets without the block behave
/// exactly as before ([`harness_spec_files`]).
pub const HARNESS_SPEC_MARKER: &str = "Harness spec:";

/// The TKT018 marker line (MAMBO-3-66): opens the optional
/// invariant-stamp block. Each entry names one `INV-<N>` id the owning
/// program's requirements document declares under its `Named invariants:`
/// section (MAMBO-3-62) and the ticket's scope is responsible for
/// upholding. The Gate D machine half resolves and covers exactly the ids
/// this lint accepts ([`stamped_invariants`]); tickets without the block
/// behave exactly as before.
pub const INVARIANT_STAMP_MARKER: &str = "Invariants:";

/// The TKT019 marker line (MAMBO-3-58): opens the optional
/// authorized-skeleton-changes block. A `skeleton.v1` planning artifact
/// ships a compiling skeleton into the ticket's deliverable paths and the
/// verify stage pins its public surface against the candidate; this block
/// is the single human escape hatch that guard honors, naming one shipped
/// `pub` item per entry as `<repo-relative .rs path>::<item name>`. Its
/// shape is lint-enforced at intake and parsed identically by the guard
/// ([`authorized_skeleton_changes`]).
pub const AUTHORIZED_SKELETON_CHANGES_MARKER: &str = "Authorized skeleton changes:";

/// Guard source paths this rule polices (SALSA-3-30, gap ledger row #46):
/// a ticket naming one of these as a substring of its `Required change`
/// section must also carry a corpus-validation acceptance criterion
/// ([`check_guard_corpus_validation`]). Adding a path is the entire
/// extension mechanism: one more string literal.
pub static GUARD_SOURCE_PATHS: &[&str] = &["crates/gh/src/admission.rs"];

const SPRINT: &str = "**Sprint:**";
const PRIORITY: &str = "**Priority:**";
const EFFORT: &str = "**Effort:**";
const STATUS: &str = "**Status:**";
const DEPENDS_ON: &str = "**Depends on:**";
const SPEC_BASIS: &str = "**Spec basis:**";
const AMENDMENT_OPENER: &str = "(amended ";
const OPERATOR_STATED_TAG: &str = "(operator-stated:";
const DERIVED_TAG: &str = "(derived:";
const RATIFIED_MARKER: &str = "**Ratified:**";

/// The complete rule table. Table-driven by design: adding a rule means
/// adding one entry here plus its normative sentence in the template.
pub static RULES: &[Rule] = &[
    Rule {
        id: "TKT001",
        requirement: "Line 1 MUST be the title heading `# MAMBO-<N>-<NN> — <title>` \
                      (an em dash, and a non-empty title). The historical \
                      `SALSA-` prefix is accepted for pre-rebrand tickets.",
        remedy: "retitle line 1 to `# MAMBO-N-NN — <title>`",
        check: check_title,
    },
    Rule {
        id: "TKT002",
        requirement: "The prelude MUST contain each metadata key **Sprint:**, \
                      **Priority:**, **Effort:**, and **Status:** exactly once, in \
                      that order, before **Depends on:**.",
        remedy: "add the missing key, remove the duplicate, or restore the order \
                 Sprint, Priority, Effort, Status",
        check: check_metadata_keys,
    },
    Rule {
        id: "TKT003",
        requirement: "The **Status:** value MUST start with one of PROPOSED, PLANNED, \
                      PARKED, BLOCKED, BUILDING, MERGED, or CUT (a parenthetical may \
                      follow).",
        remedy: "use a closed-vocabulary status word (PROPOSED, PLANNED, PARKED, \
                 BLOCKED, BUILDING, MERGED, CUT)",
        check: check_status_vocabulary,
    },
    Rule {
        id: "TKT004",
        requirement: "The prelude MUST contain **Depends on:** exactly once, with its \
                      value starting on the same line.",
        remedy: "add `**Depends on:** <dependencies or none>` to the prelude",
        check: check_depends_on,
    },
    Rule {
        id: "TKT005",
        requirement: "The prelude MUST contain **Spec basis:** exactly once, after \
                      **Depends on:**, with its value starting on the same line.",
        remedy: "add `**Spec basis:** <authority>` to the prelude, after \
                 **Depends on:**",
        check: check_spec_basis,
    },
    Rule {
        id: "TKT006",
        requirement: "Each required section — Why, Required change, Acceptance \
                      criteria, Out of scope, Permitted new dependencies — MUST \
                      appear exactly once as a level-2 (`##`) heading.",
        remedy: "add the missing `## N. <section>` heading, or remove the duplicate",
        check: check_required_sections,
    },
    Rule {
        id: "TKT007",
        requirement: "The required sections MUST appear in the template order: Why, \
                      Required change, Acceptance criteria, Out of scope, Permitted \
                      new dependencies (additional sections may appear between them).",
        remedy: "reorder the sections to the template order",
        check: check_section_order,
    },
    Rule {
        id: "TKT008",
        requirement: "The Acceptance criteria section MUST contain at least one \
                      checkbox-style criterion (a list item carrying `[ ]` or `[x]`).",
        remedy: "make at least one acceptance criterion a checkbox list item, e.g. \
                 `- [ ] <criterion>` or `1. [ ] <criterion>`",
        check: check_acceptance_checkbox,
    },
    Rule {
        id: "TKT009",
        requirement: "The Out of scope section MUST NOT be empty.",
        remedy: "state explicitly what is out of scope",
        check: check_out_of_scope_nonempty,
    },
    Rule {
        id: "TKT010",
        requirement: "A ticket MUST NOT contain more than one amendment block \
                      (`(amended <date> …)`).",
        remedy: "collapse the amendments into one block, or rewrite the ticket clean",
        check: check_amendment_cardinality,
    },
    Rule {
        id: "TKT011",
        requirement: "Every backticked file:line citation MUST have the form \
                      `path:line` or `path:line-line`.",
        remedy: "cite verified claims as `path:line` or `path:line-line`",
        check: check_citation_syntax,
    },
    Rule {
        id: "TKT012",
        requirement: "A ticket whose numeric phase in the TKT001 title is 7 or \
                      greater MUST contain a Live seams section exactly once as a \
                      level-2 (`##`) heading, after Permitted new dependencies. The \
                      section MUST NOT be empty: it MUST enumerate every boundary the \
                      offline tests stub, each paired with the scripted live check \
                      that covers it — or state `None.` followed by a one-sentence \
                      justification.",
        remedy: "add a `## Live seams` section after Permitted new dependencies \
                 pairing every stubbed boundary with its scripted live check, or \
                 state `None.` followed by a one-sentence justification",
        check: check_live_seams,
    },
    Rule {
        id: "TKT013",
        requirement: "In a ticket whose numeric phase in the TKT001 title is 7 or \
                      greater, every enforced quantitative limit — a currency amount \
                      (`$` plus a digit, or a standalone number followed by `USD`) or \
                      a standalone number in the same sentence as one of the keywords \
                      cap, ceiling, cutoff, limit, budget, timeout, max — MUST carry \
                      an inline provenance tag `(operator-stated: <source>)` or \
                      `(derived: <one-line derivation>)` in the same sentence; a \
                      `derived:` tag MUST carry a `**Ratified:**` line before the \
                      Status may leave PROPOSED.",
        remedy: "tag the limit `(operator-stated: <source>)` or `(derived: <one-line \
                 derivation>)` in its sentence; a derived limit needs a \
                 `**Ratified:** <operator>, <date> — <the approved limit>` line \
                 before the Status leaves PROPOSED, and lands as operator-overridable \
                 configuration with a documented default, never a hard constant",
        check: check_quant_limit_provenance,
    },
    Rule {
        id: "TKT014",
        requirement: "An `Authorized test removals:` block, when present, MUST list \
                      at least one entry, and every entry MUST be a list item \
                      carrying one fully qualified test path (`::`-separated \
                      identifier segments) and nothing else.",
        remedy: "list each authorized removal as `- <module::path::test_name>`, one \
                 fully qualified test path per line, directly under the \
                 `Authorized test removals:` marker",
        check: check_authorized_test_removals,
    },
    Rule {
        id: "TKT015",
        requirement: "A `Deliverable paths:` block, when present, MUST list at least \
                      one entry; every entry MUST be a normalized repo-relative path \
                      list item, and every listed path MUST map to exactly one \
                      registered verification profile (tier-1 or artifact).",
        remedy: "declare each deliverable as `- <repo-relative path>` under the \
                 `Deliverable paths:` marker, and keep every path inside a mapped \
                 workspace or artifact class (ADR-0013: no profile, no admission)",
        check: check_deliverable_paths,
    },
    Rule {
        id: "TKT016",
        requirement: "A `Mutation policy:` block, when present, MUST name at least \
                      one mutation scope; every scope MUST be a repo-relative `.rs` \
                      path (optionally `::function`) lying inside the ticket's \
                      declared `Deliverable paths:`, and at most one \
                      `wall-time bound: <N>s — <provenance>` entry may bound the \
                      per-scope run.",
        remedy: "declare each scope as `- <path.rs>` or `- <path.rs>::<function>` \
                 under the `Mutation policy:` marker, keep every scope inside the \
                 ticket's `Deliverable paths:` block, and state any wall-time bound \
                 exactly once as `- wall-time bound: <N>s — <provenance>`",
        check: check_mutation_policy,
    },
    Rule {
        id: "TKT017",
        requirement: "A `Harness spec:` block, when present, MUST name at least one \
                      shipped specification file; every entry MUST be a normalized \
                      repo-relative path that maps to a registered verification \
                      profile and lies inside the ticket's declared `Deliverable \
                      paths:`.",
        remedy: "list each shipped spec file as `- <repo-relative path>` under the \
                 `Harness spec:` marker, and keep every path inside the ticket's \
                 `Deliverable paths:` block so the verify stage can pin it",
        check: check_harness_spec,
    },
    Rule {
        id: "TKT018",
        requirement: "An `Invariants:` block, when present, MUST stamp at least one \
                      invariant; every entry MUST be a list item carrying one \
                      invariant id of the form `INV-<N>` (N a positive integer, \
                      written without leading zeros) and nothing else.",
        remedy: "stamp each invariant the ticket upholds as `- INV-<N>` under the \
                 `Invariants:` marker, one id per line and nothing else on the line, \
                 using the ids the program's requirements document declares under \
                 `Named invariants:`",
        check: check_invariant_stamps,
    },
    Rule {
        id: "TKT019",
        requirement: "An `Authorized skeleton changes:` block, when present, MUST \
                      list at least one entry, and every entry MUST name one shipped \
                      skeleton item as `<repo-relative .rs path>::<item name>` — a \
                      normalized path and a single identifier — and nothing else.",
        remedy: "name each authorized change as `- <path.rs>::<pub item name>`, one \
                 shipped skeleton item per line, directly under the `Authorized \
                 skeleton changes:` marker",
        check: check_authorized_skeleton_changes,
    },
    Rule {
        id: "TKT020",
        requirement: "When a ticket's `Required change` section names a configured \
                      guard source path, its `Acceptance criteria` section MUST \
                      contain a corpus-validation criterion: the token `corpus` and \
                      a backticked name for the required unit test.",
        remedy: "in the Acceptance criteria section, state `corpus` and name in \
                 backticks the required unit test that walks the tracked corpus \
                 (e.g. `git ls-files`) and asserts the guard refuses none of it \
                 (gap ledger row #46)",
        check: check_guard_corpus_validation,
    },
];

/// Lint one ticket's full text against [`RULES`].
///
/// Never fails and never panics: malformed input produces violations,
/// not errors. The returned violations are sorted by
/// `(line, column, rule id)`, so output is deterministic for identical
/// input regardless of environment.
#[must_use]
pub fn lint_ticket(content: &str) -> Vec<Violation> {
    let source = TicketSource::parse(content);
    let mut violations: Vec<Violation> = Vec::new();
    for rule in RULES {
        for finding in (rule.check)(&source) {
            violations.push(Violation {
                rule: rule.id,
                line: finding.line,
                column: finding.column,
                message: finding.message,
                remedy: rule.remedy,
            });
        }
    }
    violations.sort_by(|a, b| (a.line, a.column, a.rule).cmp(&(b.line, b.column, b.rule)));
    violations
}

/// One source line with its fenced-code-block classification.
struct SourceLine<'a> {
    /// 1-based line number.
    number: usize,
    text: &'a str,
    /// Inside (or delimiting) a ``` fence; excluded from all scans.
    fenced: bool,
}

/// A level-2 heading outside code fences.
struct Heading<'a> {
    /// 1-based line number.
    line: usize,
    /// Heading text after `## `.
    text: &'a str,
}

/// Structural extraction of a ticket. Extraction never fails; each
/// rule inspects the parts it needs, so one structural defect cannot
/// suppress evaluation of independent rules.
struct TicketSource<'a> {
    lines: Vec<SourceLine<'a>>,
    /// Number of leading lines before the first level-2 heading.
    prelude_len: usize,
    headings: Vec<Heading<'a>>,
}

impl<'a> TicketSource<'a> {
    fn parse(content: &'a str) -> Self {
        let mut lines = Vec::new();
        let mut in_fence = false;
        for (index, text) in content.lines().enumerate() {
            let is_delimiter = text.trim_start().starts_with("```");
            if is_delimiter {
                in_fence = !in_fence;
            }
            lines.push(SourceLine {
                number: index + 1,
                text,
                // Delimiter lines themselves count as fenced.
                fenced: in_fence || is_delimiter,
            });
        }
        let headings: Vec<Heading<'a>> = lines
            .iter()
            .filter(|line| !line.fenced)
            .filter_map(|line| {
                line.text.strip_prefix("## ").map(|text| Heading {
                    line: line.number,
                    text: text.trim(),
                })
            })
            .collect();
        let prelude_len = headings
            .first()
            .map_or(lines.len(), |heading| heading.line - 1);
        Self {
            lines,
            prelude_len,
            headings,
        }
    }

    /// Non-fenced prelude lines (before the first `##` heading).
    fn prelude_lines(&self) -> impl Iterator<Item = &SourceLine<'a>> {
        self.lines[..self.prelude_len]
            .iter()
            .filter(|line| !line.fenced)
    }

    /// All occurrences of `marker` in the prelude, as
    /// `(line number, 1-based character column)`, in source order.
    fn prelude_marker_positions(&self, marker: &str) -> Vec<(usize, usize)> {
        let mut positions = Vec::new();
        for line in self.prelude_lines() {
            let mut start = 0;
            while let Some(found) = line.text[start..].find(marker) {
                let byte_offset = start + found;
                let column = line.text[..byte_offset].chars().count() + 1;
                positions.push((line.number, column));
                start = byte_offset + marker.len();
            }
        }
        positions
    }

    /// The remainder of the line after the single `marker` occurrence.
    fn prelude_marker_value(&self, marker: &str) -> Option<&'a str> {
        self.prelude_lines().find_map(|line| {
            line.text
                .find(marker)
                .map(|offset| &line.text[offset + marker.len()..])
        })
    }

    /// Headings matching a required section name (template match: the
    /// text after optional `N. ` numbering equals the name or continues
    /// with a non-alphanumeric character).
    fn matching_headings(&self, name: &str) -> Vec<&Heading<'a>> {
        self.headings
            .iter()
            .filter(|heading| section_name_matches(heading.text, name))
            .collect()
    }

    /// Content lines of the uniquely matching section: the heading's
    /// 1-based line and the lines up to the next `##` heading or EOF.
    /// `None` unless exactly one heading matches (TKT006 owns that
    /// diagnostic; dependent rules stay silent).
    fn section_content(&self, name: &str) -> Option<(usize, Vec<&SourceLine<'a>>)> {
        let matches = self.matching_headings(name);
        let [heading] = matches.as_slice() else {
            return None;
        };
        let start = heading.line; // 0-based index of the line after the heading
        let end = self
            .headings
            .iter()
            .map(|other| other.line)
            .filter(|&line| line > heading.line)
            .min()
            .map_or(self.lines.len(), |next| next - 1);
        let content = self.lines[start..end]
            .iter()
            .filter(|line| !line.fenced)
            .collect();
        Some((heading.line, content))
    }
}

/// `heading` (after `## `) matches required section `name` when the
/// optional `N. ` numbering is stripped and the text equals `name` or
/// continues with a non-alphanumeric character (e.g.
/// `1. Why — a live defect, not a hypothetical` matches `Why`).
fn section_name_matches(heading: &str, name: &str) -> bool {
    let unnumbered = strip_list_number(heading).unwrap_or(heading);
    match unnumbered.strip_prefix(name) {
        Some(rest) => !rest.chars().next().is_some_and(char::is_alphanumeric),
        None => false,
    }
}

/// Strips a `N. ` or `N) ` ordered-list/numbering prefix.
fn strip_list_number(text: &str) -> Option<&str> {
    let digits_end = text.find(|c: char| !c.is_ascii_digit())?;
    if digits_end == 0 {
        return None;
    }
    let rest = &text[digits_end..];
    let rest = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'))?;
    let trimmed = rest.trim_start();
    if trimmed.len() == rest.len() {
        return None; // require whitespace after the marker
    }
    Some(trimmed)
}

// --- rule checks -----------------------------------------------------------

fn check_title(source: &TicketSource) -> Vec<Finding> {
    let first = source.lines.first().map_or("", |line| line.text);
    if title_line_is_valid(first) {
        Vec::new()
    } else {
        vec![Finding::new(
            1,
            1,
            "the first line is not a ticket title of the form \
             `# MAMBO-<N>-<NN> — <title>` (or the historical `SALSA-` prefix)"
                .to_owned(),
        )]
    }
}

fn title_line_is_valid(line: &str) -> bool {
    // `MAMBO-` is the current ticket-ID prefix; `SALSA-` is accepted for
    // historical (pre-rebrand) tickets, which are immutable by policy.
    let Some(rest) = line
        .strip_prefix("# MAMBO-")
        .or_else(|| line.strip_prefix("# SALSA-"))
    else {
        return false;
    };
    let Some((ticket_id, title)) = rest.split_once(" — ") else {
        return false;
    };
    let mut parts = ticket_id.split('-');
    let (Some(phase), Some(number), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let all_digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    all_digits(phase) && all_digits(number) && !title.trim().is_empty()
}

fn check_metadata_keys(source: &TicketSource) -> Vec<Finding> {
    let keys = [SPRINT, PRIORITY, EFFORT, STATUS];
    let mut findings = Vec::new();
    let mut last_position: Option<(usize, usize)> = None;
    let mut ordered = true;
    for key in keys {
        let positions = source.prelude_marker_positions(key);
        match positions.as_slice() {
            [] => findings.push(Finding::whole_file(format!(
                "metadata key {key} is missing from the ticket prelude"
            ))),
            [position] => {
                if last_position.is_some_and(|previous| *position < previous) {
                    ordered = false;
                    findings.push(Finding::new(
                        position.0,
                        position.1,
                        format!(
                            "metadata key {key} is out of order; required order is \
                             Sprint, Priority, Effort, Status"
                        ),
                    ));
                }
                last_position = Some(*position);
            }
            [_, duplicates @ ..] => {
                for duplicate in duplicates {
                    findings.push(Finding::new(
                        duplicate.0,
                        duplicate.1,
                        format!("metadata key {key} appears more than once"),
                    ));
                }
            }
        }
    }
    if ordered
        && let (Some(status), Some(depends)) = (
            source.prelude_marker_positions(STATUS).first().copied(),
            source.prelude_marker_positions(DEPENDS_ON).first().copied(),
        )
        && depends < status
    {
        findings.push(Finding::new(
            status.0,
            status.1,
            format!("metadata key {STATUS} must appear before {DEPENDS_ON}"),
        ));
    }
    findings
}

/// The single `**Status:**` occurrence as `(line, column, value)`,
/// handling the wrapped metadata block (a value starting on the next
/// non-blank prelude line is valid). `None` when the key is missing or
/// duplicated (TKT002 owns those diagnostics).
fn status_occurrence(source: &TicketSource) -> Option<(usize, usize, String)> {
    let positions = source.prelude_marker_positions(STATUS);
    let [(line, column)] = positions.as_slice() else {
        return None;
    };
    let same_line = source
        .prelude_marker_value(STATUS)
        .unwrap_or("")
        .trim()
        .to_owned();
    let value = if same_line.is_empty() {
        source
            .prelude_lines()
            .filter(|candidate| candidate.number > *line)
            .map(|candidate| candidate.text.trim())
            .find(|text| !text.is_empty())
            .unwrap_or("")
            .to_owned()
    } else {
        same_line
    };
    Some((*line, *column, value))
}

/// The leading upper-case word of the `**Status:**` value — the
/// closed-vocabulary candidate (`PROPOSED`, `MERGED`, …).
fn status_first_word(value: &str) -> String {
    value
        .chars()
        .take_while(|c| c.is_ascii_uppercase())
        .collect()
}

fn check_status_vocabulary(source: &TicketSource) -> Vec<Finding> {
    let Some((line, column, value)) = status_occurrence(source) else {
        return Vec::new(); // TKT002 owns missing/duplicate **Status:**.
    };
    let first_word = status_first_word(&value);
    if STATUS_VOCABULARY.contains(&first_word.as_str()) {
        Vec::new()
    } else {
        vec![Finding::new(
            line,
            column,
            format!(
                "status value {value:?} does not start with a closed-vocabulary \
                 status word"
            ),
        )]
    }
}

fn check_single_valued_marker(source: &TicketSource, marker: &str) -> Vec<Finding> {
    let positions = source.prelude_marker_positions(marker);
    match positions.as_slice() {
        [] => vec![Finding::whole_file(format!(
            "{marker} is missing from the ticket prelude"
        ))],
        [(line, column)] => {
            let value = source.prelude_marker_value(marker).unwrap_or("");
            if value.trim().is_empty() {
                vec![Finding::new(
                    *line,
                    *column,
                    format!("{marker} has no value on its own line"),
                )]
            } else {
                Vec::new()
            }
        }
        [_, duplicates @ ..] => duplicates
            .iter()
            .map(|(line, column)| {
                Finding::new(*line, *column, format!("{marker} appears more than once"))
            })
            .collect(),
    }
}

fn check_depends_on(source: &TicketSource) -> Vec<Finding> {
    check_single_valued_marker(source, DEPENDS_ON)
}

fn check_spec_basis(source: &TicketSource) -> Vec<Finding> {
    let mut findings = check_single_valued_marker(source, SPEC_BASIS);
    if let (Some(spec), Some(depends)) = (
        source.prelude_marker_positions(SPEC_BASIS).first().copied(),
        source.prelude_marker_positions(DEPENDS_ON).first().copied(),
    ) && spec < depends
    {
        findings.push(Finding::new(
            spec.0,
            spec.1,
            format!("{SPEC_BASIS} must appear after {DEPENDS_ON}"),
        ));
    }
    findings
}

fn check_required_sections(source: &TicketSource) -> Vec<Finding> {
    let mut findings = Vec::new();
    for name in REQUIRED_SECTIONS {
        let matches = source.matching_headings(name);
        match matches.as_slice() {
            [] => findings.push(Finding::whole_file(format!(
                "required section \"{name}\" has no `##` heading"
            ))),
            [_] => {}
            [_, duplicates @ ..] => {
                for duplicate in duplicates {
                    findings.push(Finding::new(
                        duplicate.line,
                        1,
                        format!("required section \"{name}\" appears more than once"),
                    ));
                }
            }
        }
    }
    findings
}

fn check_section_order(source: &TicketSource) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut highest_line = 0;
    for name in REQUIRED_SECTIONS {
        let matches = source.matching_headings(name);
        let [heading] = matches.as_slice() else {
            continue; // TKT006 owns missing/duplicate sections.
        };
        if heading.line < highest_line {
            findings.push(Finding::new(
                heading.line,
                1,
                format!(
                    "section \"{name}\" is out of order; required order is Why, \
                     Required change, Acceptance criteria, Out of scope, Permitted \
                     new dependencies"
                ),
            ));
        } else {
            highest_line = heading.line;
        }
    }
    findings
}

fn check_acceptance_checkbox(source: &TicketSource) -> Vec<Finding> {
    let Some((heading_line, content)) = source.section_content("Acceptance criteria") else {
        return Vec::new(); // TKT006 owns the missing section.
    };
    if content.iter().any(|line| is_checkbox_item(line.text)) {
        Vec::new()
    } else {
        vec![Finding::new(
            heading_line,
            1,
            "the Acceptance criteria section contains no checkbox-style criterion".to_owned(),
        )]
    }
}

/// A list item (`-`, `*`, `+`, `N.`, or `N)`) carrying a `[ ]`, `[x]`,
/// or `[X]` checkbox.
fn is_checkbox_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    let after_marker = ["- ", "* ", "+ "]
        .iter()
        .find_map(|marker| trimmed.strip_prefix(marker))
        .or_else(|| strip_list_number(trimmed));
    let Some(rest) = after_marker else {
        return false;
    };
    let rest = rest.trim_start();
    ["[ ]", "[x]", "[X]"].iter().any(|checkbox| {
        rest.strip_prefix(checkbox)
            .is_some_and(|after| after.is_empty() || after.starts_with(' '))
    })
}

fn check_out_of_scope_nonempty(source: &TicketSource) -> Vec<Finding> {
    let Some((heading_line, content)) = source.section_content("Out of scope") else {
        return Vec::new(); // TKT006 owns the missing section.
    };
    if content.iter().any(|line| !line.text.trim().is_empty()) {
        Vec::new()
    } else {
        vec![Finding::new(
            heading_line,
            1,
            "the Out of scope section is empty".to_owned(),
        )]
    }
}

fn check_amendment_cardinality(source: &TicketSource) -> Vec<Finding> {
    let mut occurrences = Vec::new();
    for line in source.lines.iter().filter(|line| !line.fenced) {
        let mut start = 0;
        while let Some(found) = line.text[start..].find(AMENDMENT_OPENER) {
            let byte_offset = start + found;
            let column = line.text[..byte_offset].chars().count() + 1;
            occurrences.push((line.number, column));
            start = byte_offset + AMENDMENT_OPENER.len();
        }
    }
    occurrences
        .iter()
        .skip(1)
        .map(|(line, column)| {
            Finding::new(
                *line,
                *column,
                "more than one amendment block; a ticket carries at most one amendment".to_owned(),
            )
        })
        .collect()
}

fn check_citation_syntax(source: &TicketSource) -> Vec<Finding> {
    let mut findings = Vec::new();
    for line in source.lines.iter().filter(|line| !line.fenced) {
        for (column, span) in backtick_spans(line.text) {
            if is_citation_candidate(span) && !is_valid_citation(span) {
                findings.push(Finding::new(
                    line.number,
                    column,
                    format!(
                        "`{span}` looks like a file:line citation but is not \
                         `path:line` or `path:line-line`"
                    ),
                ));
            }
        }
    }
    findings
}

/// Single-backtick inline code spans on one line, as
/// `(1-based character column of the span's first character, span)`.
fn backtick_spans(line: &str) -> Vec<(usize, &str)> {
    let mut spans = Vec::new();
    let mut column = 0;
    let mut open: Option<(usize, usize)> = None; // (column after tick, byte offset)
    for (byte_offset, ch) in line.char_indices() {
        column += 1;
        if ch != '`' {
            continue;
        }
        match open.take() {
            None => open = Some((column + 1, byte_offset + ch.len_utf8())),
            Some((start_column, start_offset)) => {
                spans.push((start_column, &line[start_offset..byte_offset]));
            }
        }
    }
    spans
}

/// A span attempts a file:line citation when a `:` is immediately
/// preceded by a `.`-separated lowercase-alphabetic extension and
/// immediately followed by a digit. This excludes hosts/ports
/// (`127.0.0.1:9070`), image tags (`restatedev/restate:1.8.1`), and
/// digests (`sha256:…`).
fn is_citation_candidate(span: &str) -> bool {
    span.match_indices(':').any(|(offset, _)| {
        let digit_follows = span[offset + 1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit());
        digit_follows && ends_with_file_extension(&span[..offset])
    })
}

fn ends_with_file_extension(head: &str) -> bool {
    head.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && !extension.is_empty()
            && extension.chars().all(|c| c.is_ascii_lowercase())
    })
}

/// The numeric phase of a valid TKT001 title line, `None` when the
/// title does not parse (TKT001 owns that diagnostic). A phase too
/// large for `u64` is still numeric and is treated as above the
/// TKT012 cutoff.
fn title_phase(source: &TicketSource) -> Option<u64> {
    let first = source.lines.first().map_or("", |line| line.text);
    if !title_line_is_valid(first) {
        return None;
    }
    let rest = first
        .strip_prefix("# MAMBO-")
        .or_else(|| first.strip_prefix("# SALSA-"))?;
    let (ticket_id, _) = rest.split_once(" — ")?;
    let phase = ticket_id.split('-').next()?;
    Some(phase.parse().unwrap_or(u64::MAX))
}

fn check_live_seams(source: &TicketSource) -> Vec<Finding> {
    let Some(phase) = title_phase(source) else {
        return Vec::new(); // TKT001 owns an unparseable title.
    };
    if phase < LIVE_SEAMS_PHASE_CUTOFF {
        return Vec::new(); // Pre-cutoff tickets are immutable recorded history.
    }
    let matches = source.matching_headings(LIVE_SEAMS_SECTION);
    match matches.as_slice() {
        [] => {
            return vec![Finding::whole_file(format!(
                "section \"{LIVE_SEAMS_SECTION}\" has no `##` heading (required for \
                 phase-{LIVE_SEAMS_PHASE_CUTOFF}-and-later tickets)"
            ))];
        }
        [_] => {}
        [_, duplicates @ ..] => {
            return duplicates
                .iter()
                .map(|duplicate| {
                    Finding::new(
                        duplicate.line,
                        1,
                        format!("section \"{LIVE_SEAMS_SECTION}\" appears more than once"),
                    )
                })
                .collect();
        }
    }
    let Some((heading_line, content)) = source.section_content(LIVE_SEAMS_SECTION) else {
        return Vec::new(); // Unreachable: exactly one heading matched above.
    };
    let mut findings = Vec::new();
    if let [dependencies] = source
        .matching_headings("Permitted new dependencies")
        .as_slice()
        && heading_line < dependencies.line
    {
        findings.push(Finding::new(
            heading_line,
            1,
            format!(
                "section \"{LIVE_SEAMS_SECTION}\" must appear after \
                 \"Permitted new dependencies\""
            ),
        ));
    }
    let text = content
        .iter()
        .map(|line| line.text.trim())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        findings.push(Finding::new(
            heading_line,
            1,
            format!("the {LIVE_SEAMS_SECTION} section is empty"),
        ));
    } else if let Some(justification) = text.strip_prefix("None.")
        && justification.trim().is_empty()
    {
        findings.push(Finding::new(
            heading_line,
            1,
            format!(
                "the {LIVE_SEAMS_SECTION} section states `None.` without the \
                 one-sentence justification"
            ),
        ));
    }
    findings
}

fn check_quant_limit_provenance(source: &TicketSource) -> Vec<Finding> {
    let Some(phase) = title_phase(source) else {
        return Vec::new(); // TKT001 owns an unparseable title.
    };
    if phase < QUANT_PROVENANCE_PHASE_CUTOFF {
        return Vec::new(); // Pre-cutoff tickets are immutable recorded history.
    }
    let mut findings = Vec::new();
    let mut derived_tagged = false;
    let mut ratified = false;
    for line in source.lines.iter().filter(|line| !line.fenced) {
        if let Some(value) = line.text.trim_start().strip_prefix(RATIFIED_MARKER) {
            // Ratification lines restate the approved limit; never scanned.
            if !value.trim().is_empty() {
                ratified = true;
            }
            continue;
        }
        // Inline code spans are never scanned: citations, hosts, ports,
        // image tags, and env names are not enforced limits.
        let scrubbed = scrub_inline_code(line.text);
        if scrubbed.contains(DERIVED_TAG) {
            derived_tagged = true;
        }
        for (offset, sentence) in sentences(&scrubbed) {
            if sentence.contains(OPERATOR_STATED_TAG) || sentence.contains(DERIVED_TAG) {
                continue; // Provenance is recorded in the same sentence.
            }
            if let Some((index, token)) = limit_trigger(&sentence) {
                findings.push(Finding::new(
                    line.number,
                    offset + index + 1,
                    format!(
                        "enforced-limit candidate `{token}` carries no provenance \
                         tag in its sentence"
                    ),
                ));
            }
        }
    }
    if derived_tagged
        && !ratified
        && status_occurrence(source)
            .is_some_and(|(_, _, value)| status_first_word(&value) != "PROPOSED")
    {
        findings.push(Finding::whole_file(
            "a `derived:` provenance tag has no `**Ratified:**` line with a \
             non-empty value, and the Status has left PROPOSED"
                .to_owned(),
        ));
    }
    findings
}

/// Replaces the characters of inline single-backtick code spans
/// (backticks included) with spaces, preserving every character
/// position so columns reported against the scrubbed line are valid in
/// the original.
fn scrub_inline_code(line: &str) -> String {
    let mut chars: Vec<char> = line.chars().collect();
    let mut spans = Vec::new();
    let mut open: Option<usize> = None;
    for (index, ch) in chars.iter().enumerate() {
        if *ch != '`' {
            continue;
        }
        match open.take() {
            None => open = Some(index),
            Some(start) => spans.push((start, index)),
        }
    }
    for (start, end) in spans {
        for scrubbed in &mut chars[start..=end] {
            *scrubbed = ' ';
        }
    }
    chars.into_iter().collect()
}

/// Splits one line into sentences at `.`, `!`, or `?` followed by
/// whitespace or end of line, returned as
/// `(0-based char offset, sentence)`. Decimal points (`$5.00`) never
/// split because a digit, not whitespace, follows them.
fn sentences(text: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut result = Vec::new();
    let mut start = 0;
    for (index, ch) in chars.iter().enumerate() {
        let terminator = matches!(ch, '.' | '!' | '?');
        if terminator && chars.get(index + 1).is_none_or(|next| next.is_whitespace()) {
            result.push((start, chars[start..=index].iter().collect()));
            start = index + 1;
        }
    }
    if start < chars.len() {
        result.push((start, chars[start..].iter().collect()));
    }
    result
}

/// The first enforced-limit candidate in one sentence, as
/// `(0-based char index, matched token)`: a currency amount (`$` plus
/// a digit, or a standalone number followed by the standalone word
/// `USD`), or — when a TKT013 keyword appears in the sentence — the
/// first standalone number.
fn limit_trigger(sentence: &str) -> Option<(usize, String)> {
    let chars: Vec<char> = sentence.chars().collect();
    // Currency: `$` immediately followed by a digit.
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '$' && chars.get(index + 1).is_some_and(char::is_ascii_digit) {
            let amount: String = chars[index + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit() || **c == '.')
                .collect();
            let token = format!("${}", amount.trim_end_matches('.'));
            return Some((index, token));
        }
    }
    let numbers = standalone_numbers(&chars);
    // Currency: a standalone number followed by the standalone word `USD`.
    for (index, token) in &numbers {
        let mut after = index + token.chars().count();
        let mut whitespace = 0;
        while chars.get(after).is_some_and(|c| c.is_whitespace()) {
            after += 1;
            whitespace += 1;
        }
        let usd_follows = whitespace > 0
            && chars[after..].starts_with(&['U', 'S', 'D'])
            && chars
                .get(after + 3)
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_');
        if usd_follows {
            return Some((*index, format!("{token} USD")));
        }
    }
    // Keyword-adjacent: any standalone number in a keyword sentence.
    if sentence_has_keyword(&chars) {
        return numbers.into_iter().next();
    }
    None
}

/// Standalone numbers in one sentence as
/// `(0-based char index, token)`: a maximal run of digits and interior
/// decimal points, not immediately adjacent to a letter, a digit, `-`,
/// `_`, `/`, or `:` — so versions trip only beside a keyword, and
/// ports, line ranges, dates, times, and rule/ticket ids never
/// qualify.
fn standalone_numbers(chars: &[char]) -> Vec<(usize, String)> {
    let joins_adjacent = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | ':');
    let mut numbers = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if !chars[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let mut end = index;
        while chars
            .get(end)
            .is_some_and(|c| c.is_ascii_digit() || *c == '.')
        {
            end += 1;
        }
        // Trailing dots are sentence punctuation, not decimals.
        while chars[end - 1] == '.' {
            end -= 1;
        }
        let standalone = (index == 0 || !joins_adjacent(&chars[index - 1]))
            && chars.get(end).is_none_or(|c| !joins_adjacent(c));
        if standalone {
            numbers.push((index, chars[index..end].iter().collect()));
        }
        index = end.max(index + 1);
        while chars.get(index).is_some_and(|c| c.is_ascii_digit()) {
            index += 1; // Skip the rest of a non-standalone run.
        }
    }
    numbers
}

/// Whether any TKT013 keyword appears as a case-insensitive whole word
/// (a maximal ASCII-alphabetic run) in the sentence.
fn sentence_has_keyword(chars: &[char]) -> bool {
    let mut index = 0;
    while index < chars.len() {
        if !chars[index].is_ascii_alphabetic() {
            index += 1;
            continue;
        }
        let mut end = index;
        while chars.get(end).is_some_and(char::is_ascii_alphabetic) {
            end += 1;
        }
        let word: String = chars[index..end]
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if QUANT_LIMIT_KEYWORDS.contains(&word.as_str()) {
            return true;
        }
        index = end;
    }
    false
}

/// `path.ext:N` or `path.ext:N-N`, nothing else.
fn is_valid_citation(span: &str) -> bool {
    let Some((head, tail)) = span.split_once(':') else {
        return false;
    };
    if !ends_with_file_extension(head) || head.chars().any(char::is_whitespace) {
        return false;
    }
    let all_digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    match tail.split_once('-') {
        None => all_digits(tail),
        Some((from, to)) => all_digits(from) && all_digits(to),
    }
}

// ---------------------------------------------------------------------
// Seam-citation lint (MAMBO-3-57): ticket-cited code must exist at the
// pinned base commit.
//
// Opt-in and separate from the pure template [`RULES`]: the check needs
// file content at a base COMMIT (never the working tree), so the caller
// supplies a resolver — the CLI backs it with `git show <base>:<path>`.
// Tickets without a `Cited seams:` section produce no citations and the
// check is a no-op pass.
// ---------------------------------------------------------------------

/// The exact (trimmed) marker line that opens a seam-citation section.
pub const CITED_SEAMS_MARKER: &str = "Cited seams:";

/// Stable rule id for seam-citation violations (MAMBO-3-57). Not part
/// of [`RULES`]: the check is opt-in and needs base-commit IO, so it is
/// never implied by [`lint_ticket`].
pub const SEAM_RULE_ID: &str = "SEAM001";

/// Definition keywords a cited `:symbol` must follow in the file at the
/// base commit (existence and name-match only; no type-level analysis).
pub const SEAM_DEFINITION_KEYWORDS: [&str; 5] = ["fn", "struct", "enum", "trait", "const"];

const SEAM_REMEDY: &str = "cite only seams that exist at the pinned base commit, as \
                           `path` or `path:symbol` where the file defines the symbol \
                           (fn/struct/enum/trait/const name)";

/// One entry of a `Cited seams:` section: a repo-relative path, plus an
/// optional symbol whose definition must appear in that file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeamCitation {
    /// 1-based line of the list item carrying the entry.
    pub line: usize,
    /// 1-based character column of the entry text within its line.
    pub column: usize,
    /// Repo-relative path, resolved at the base commit.
    pub path: String,
    /// Symbol whose fn/struct/enum/trait/const definition must appear
    /// in the file, when the entry has the `path:symbol` form.
    pub symbol: Option<String>,
}

/// Parse every `Cited seams:` entry in a ticket.
///
/// The convention is deliberately plain: a non-fenced line whose
/// trimmed text is exactly [`CITED_SEAMS_MARKER`] opens a section; the
/// entries are the subsequent `-` list items (optionally backticked,
/// `path` or `path:symbol`, any indentation); blank lines inside the
/// section are skipped; the first non-blank line that is not a list
/// item closes it. A ticket without the marker yields no citations.
#[must_use]
pub fn cited_seams(content: &str) -> Vec<SeamCitation> {
    let source = TicketSource::parse(content);
    let mut citations = Vec::new();
    let mut in_section = false;
    for line in &source.lines {
        if line.fenced {
            in_section = false;
            continue;
        }
        let trimmed = line.text.trim();
        if trimmed == CITED_SEAMS_MARKER {
            in_section = true;
            continue;
        }
        if !in_section {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        let Some(item) = trimmed
            .strip_prefix('-')
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map(str::trim_start)
        else {
            in_section = false;
            continue;
        };
        let entry = item.trim().trim_matches('`');
        if entry.is_empty() {
            continue;
        }
        let column = line
            .text
            .find(entry)
            .map_or(1, |offset| line.text[..offset].chars().count() + 1);
        let (path, symbol) = match entry.split_once(':') {
            Some((path, symbol)) if !symbol.is_empty() => {
                (path.to_owned(), Some(symbol.to_owned()))
            }
            _ => (entry.trim_end_matches(':').to_owned(), None),
        };
        citations.push(SeamCitation {
            line: line.number,
            column,
            path,
            symbol,
        });
    }
    citations
}

/// Check every [`cited_seams`] entry against file content at the pinned
/// base commit, supplied by `read_at_base`.
///
/// `read_at_base(path)` returns `Ok(Some(content))` when the file
/// exists at the base commit, `Ok(None)` when it does not, and
/// `Err(why)` when the base itself cannot be read (unresolvable commit,
/// git unavailable). Every failure names the exact path (and symbol)
/// that did not resolve. A ticket without the section is a no-op pass.
pub fn check_cited_seams<F>(content: &str, mut read_at_base: F) -> Vec<Violation>
where
    F: FnMut(&str) -> Result<Option<String>, String>,
{
    let mut violations = Vec::new();
    for citation in cited_seams(content) {
        let message = match read_at_base(&citation.path) {
            Err(why) => Some(format!(
                "cannot read cited seam `{}` at the base commit: {why}",
                citation.path
            )),
            Ok(None) => Some(format!(
                "cited seam `{}` does not exist at the base commit",
                citation.path
            )),
            Ok(Some(file)) => match &citation.symbol {
                None => None,
                Some(symbol) if symbol_defined(&file, symbol) => None,
                Some(symbol) => Some(format!(
                    "cited symbol `{symbol}` has no fn/struct/enum/trait/const \
                     definition in `{}` at the base commit",
                    citation.path
                )),
            },
        };
        if let Some(message) = message {
            violations.push(Violation {
                rule: SEAM_RULE_ID,
                line: citation.line,
                column: citation.column,
                message,
                remedy: SEAM_REMEDY,
            });
        }
    }
    violations
}

/// Whether `file` contains a definition-shaped, whole-word match for
/// `symbol`: one of [`SEAM_DEFINITION_KEYWORDS`] followed by whitespace
/// and the symbol name. Plain text scan — boring and fast beats precise
/// and fragile.
fn symbol_defined(file: &str, symbol: &str) -> bool {
    file.lines().any(|line| line_defines_symbol(line, symbol))
}

fn line_defines_symbol(line: &str, symbol: &str) -> bool {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    for keyword in SEAM_DEFINITION_KEYWORDS {
        let mut search = 0;
        while let Some(found) = line[search..].find(keyword) {
            let start = search + found;
            let end = start + keyword.len();
            search = end;
            let preceded_by_ident = line[..start].chars().next_back().is_some_and(is_ident);
            if preceded_by_ident {
                continue;
            }
            let after = &line[end..];
            if !after.starts_with(char::is_whitespace) {
                continue;
            }
            let name = after.trim_start();
            if let Some(rest) = name.strip_prefix(symbol)
                && !rest.chars().next().is_some_and(is_ident)
            {
                return true;
            }
        }
    }
    false
}

// --- test-integrity declarations (MAMBO-3-50) -------------------------------

/// One entry of a marker-opened declaration block: the 1-based source
/// line and the payload after the `- ` list marker, trimmed.
struct BlockEntry<'a> {
    line: usize,
    payload: &'a str,
}

/// A marker-opened declaration block: the marker's 1-based line and its
/// list entries. The block is the lines immediately following a non-fenced
/// line whose trimmed text equals the marker exactly; it ends at the first
/// line that is not a `- ` list item.
struct DeclarationBlock<'a> {
    marker_line: usize,
    entries: Vec<BlockEntry<'a>>,
}

/// All `marker`-opened declaration blocks in source order. Fenced lines
/// never open a block and never contribute entries.
fn declaration_blocks<'a>(source: &TicketSource<'a>, marker: &str) -> Vec<DeclarationBlock<'a>> {
    let mut blocks = Vec::new();
    let mut index = 0;
    while index < source.lines.len() {
        let line = &source.lines[index];
        if line.fenced || line.text.trim() != marker {
            index += 1;
            continue;
        }
        let mut entries = Vec::new();
        let mut cursor = index + 1;
        while cursor < source.lines.len() {
            let candidate = &source.lines[cursor];
            let Some(payload) = (!candidate.fenced)
                .then(|| candidate.text.trim_start().strip_prefix("- "))
                .flatten()
            else {
                break;
            };
            entries.push(BlockEntry {
                line: candidate.number,
                payload: payload.trim(),
            });
            cursor += 1;
        }
        blocks.push(DeclarationBlock {
            marker_line: line.number,
            entries,
        });
        index = cursor;
    }
    blocks
}

/// `text` is a fully qualified test path: one or more non-empty
/// `[A-Za-z0-9_]` identifier segments joined by `::`.
fn is_qualified_test_path(text: &str) -> bool {
    !text.is_empty()
        && text.split("::").all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// `text` is one invariant id (MAMBO-3-66, PRD005): `INV-` followed by a
/// positive integer in either canonical unpadded form (`INV-1`, `INV-10`)
/// or canonical two-digit zero-padded form (`INV-01`..`INV-09`, matching
/// `PRD005` compiled-epic invariants). Exact string matching against the
/// PRD's declared ids is enforced downstream in decomposition validation —
/// `INV-01` is never silently normalized to `INV-1`.
fn is_invariant_id(text: &str) -> bool {
    let Some(digits) = text.strip_prefix("INV-") else {
        return false;
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    digits.parse::<u32>().is_ok_and(|number| {
        number > 0 && (digits == number.to_string() || digits == format!("{number:02}"))
    })
}

/// `text` is a normalized repo-relative path: non-empty `/`-separated
/// segments, no leading `/`, no backslash, no whitespace, and no `.`/`..`
/// traversal segments.
fn is_repo_relative_path(text: &str) -> bool {
    !text.is_empty()
        && !text.contains('\\')
        && !text.contains(char::is_whitespace)
        && text
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// The shipped deliverable-path → verification-profile mapping for this
/// repository's layout (ADR-0013 item 7: ticket lint maps each declared
/// deliverable path to exactly one profile key; the verify stage
/// dispatches per-profile command sets over the union).
///
/// Tier-1 workspaces map by prefix — `crates/` under the Rust profile,
/// `site/` and `products/` under the TypeScript profile — and everything
/// else maps to its artifact class by file shape (ADR-0013 item 5:
/// Markdown/docs, SQL, Terraform, Bicep, YAML/CI, shell, Dockerfiles,
/// "and similar" — here the TOML/JSON configuration this repository is
/// steered by). A path mapping to `None` fails intake: no profile, no
/// admission.
#[must_use]
pub fn profile_for_deliverable_path(path: &str) -> Option<&'static str> {
    if path.starts_with("crates/") {
        return Some("rust");
    }
    if path.starts_with("site/") || path.starts_with("products/") {
        return Some("typescript");
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    if name == "Dockerfile" || name.starts_with("Dockerfile.") {
        return Some("dockerfile");
    }
    match name.rsplit_once('.').map(|(_, extension)| extension)? {
        "md" => Some("markdown"),
        "sql" => Some("sql"),
        "tf" => Some("terraform"),
        "bicep" => Some("bicep"),
        "yml" | "yaml" => Some("yaml"),
        "sh" => Some("shell"),
        "toml" => Some("toml"),
        "json" => Some("json"),
        _ => None,
    }
}

/// The well-formed entries of every `Authorized test removals:` block in
/// `content` (MAMBO-3-50): the exact list the verify stage's
/// test-inventory guard consumes. Malformed entries are TKT014 intake
/// findings and are never silently honored here — the guard stays
/// fail-closed on anything the lint would reject.
#[must_use]
pub fn authorized_test_removals(content: &str) -> Vec<String> {
    let source = TicketSource::parse(content);
    declaration_blocks(&source, AUTHORIZED_TEST_REMOVALS_MARKER)
        .iter()
        .flat_map(|block| block.entries.iter())
        .filter(|entry| is_qualified_test_path(entry.payload))
        .map(|entry| entry.payload.to_owned())
        .collect()
}

/// The well-formed entries of every `Deliverable paths:` block (parent
/// tickets, MAMBO-3-50) AND every `## Deliverable paths` section (N7a
/// feature-ticket members emitted by `plan.v1`'s `tickets` stage): the exact
/// list the verify stage's suppression guard consumes when deciding whether a
/// verification-surface touch was declared. Malformed entries are TKT015
/// intake findings and are never silently honored here.
#[must_use]
pub fn deliverable_paths(content: &str) -> Vec<String> {
    let source = TicketSource::parse(content);
    let mut paths = Vec::new();
    let mut push_unique = |raw: &str| {
        let candidate = raw
            .trim()
            .strip_prefix('`')
            .and_then(|s| s.strip_suffix('`'))
            .unwrap_or(raw.trim());
        if is_repo_relative_path(candidate) && !paths.iter().any(|existing| existing == candidate) {
            paths.push(candidate.to_owned());
        }
    };
    for entry in declaration_blocks(&source, DELIVERABLE_PATHS_MARKER)
        .iter()
        .flat_map(|block| block.entries.iter())
    {
        push_unique(entry.payload);
    }
    // N7a feature tickets declare deliverable paths under an H2 section
    // (`## Deliverable paths`, without a trailing colon) and may place a blank
    // line between the heading and the first `- <path>` item.
    let mut index = 0;
    while index < source.lines.len() {
        let line = &source.lines[index];
        if line.fenced || line.text.trim() != "## Deliverable paths" {
            index += 1;
            continue;
        }
        let mut cursor = index + 1;
        while cursor < source.lines.len() {
            let candidate = &source.lines[cursor];
            if candidate.fenced {
                break;
            }
            let trimmed = candidate.text.trim();
            if trimmed.is_empty() {
                cursor += 1;
                continue;
            }
            if trimmed.starts_with('#') {
                break;
            }
            if let Some(payload) = trimmed.strip_prefix("- ") {
                push_unique(payload);
            }
            cursor += 1;
        }
        index = cursor;
    }
    paths
}

/// The well-formed entries of every `Invariants:` block in `content`
/// (MAMBO-3-66), in source order: the exact ids the Gate D machine half
/// resolves against the program's requirements document and covers.
/// Malformed entries are TKT018 intake findings and are never silently
/// honored here, so a stamp the lint would reject never counts as
/// coverage.
#[must_use]
pub fn stamped_invariants(content: &str) -> Vec<String> {
    let source = TicketSource::parse(content);
    declaration_blocks(&source, INVARIANT_STAMP_MARKER)
        .iter()
        .flat_map(|block| block.entries.iter())
        .filter(|entry| is_invariant_id(entry.payload))
        .map(|entry| entry.payload.to_owned())
        .collect()
}

/// One declared mutation scope (MAMBO-3-51): a repo-relative `.rs` path,
/// optionally narrowed to one named function, in which zero surviving
/// mutants are accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationScope {
    pub path: String,
    pub function: Option<String>,
}

/// The well-formed content of a ticket's `Mutation policy:` block
/// (MAMBO-3-51): the exact scopes and optional per-scope-run wall-time
/// bound the verify stage's mutation plane consumes. Malformed entries
/// are TKT016 intake findings and are never silently honored here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationPolicy {
    pub scopes: Vec<MutationScope>,
    pub wall_time_secs: Option<u64>,
}

fn parse_mutation_scope(payload: &str) -> Option<MutationScope> {
    let (path, function) = match payload.split_once("::") {
        Some((path, function)) => (path, Some(function)),
        None => (payload, None),
    };
    if !is_repo_relative_path(path) || !path.ends_with(".rs") {
        return None;
    }
    if let Some(function) = function {
        let identifier = !function.is_empty()
            && function
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_');
        if !identifier {
            return None;
        }
    }
    Some(MutationScope {
        path: path.to_owned(),
        function: function.map(str::to_owned),
    })
}

/// Parse one `wall-time bound: <N>s — <provenance>` payload into its
/// bound in seconds; `None` when the payload is malformed (a TKT016
/// finding, never a silently honored bound).
fn parse_mutation_bound(payload: &str) -> Option<u64> {
    let rest = payload.strip_prefix(MUTATION_BOUND_PREFIX)?;
    let (seconds, provenance) = rest.split_once(" — ")?;
    let value: u64 = seconds.strip_suffix('s')?.parse().ok()?;
    (value > 0 && !provenance.trim().is_empty()).then_some(value)
}

/// The well-formed mutation policy declared by `content`, or `None` when
/// no `Mutation policy:` block exists (MAMBO-3-51: absent section =
/// mutation plane skipped; adoption is ratcheted ticket-by-ticket).
#[must_use]
pub fn mutation_policy(content: &str) -> Option<MutationPolicy> {
    let source = TicketSource::parse(content);
    let blocks = declaration_blocks(&source, MUTATION_POLICY_MARKER);
    if blocks.is_empty() {
        return None;
    }
    let mut scopes = Vec::new();
    let mut wall_time_secs = None;
    for block in &blocks {
        for entry in &block.entries {
            if entry.payload.starts_with(MUTATION_BOUND_PREFIX) {
                if wall_time_secs.is_none() {
                    wall_time_secs = parse_mutation_bound(entry.payload);
                }
            } else if let Some(scope) = parse_mutation_scope(entry.payload) {
                scopes.push(scope);
            }
        }
    }
    Some(MutationPolicy {
        scopes,
        wall_time_secs,
    })
}

fn check_mutation_policy(source: &TicketSource) -> Vec<Finding> {
    let deliverable_blocks = declaration_blocks(source, DELIVERABLE_PATHS_MARKER);
    let deliverables: Vec<&str> = deliverable_blocks
        .iter()
        .flat_map(|block| block.entries.iter())
        .filter(|entry| is_repo_relative_path(entry.payload))
        .map(|entry| entry.payload)
        .collect();
    let covered = |path: &str| {
        deliverables
            .iter()
            .any(|deliverable| path == *deliverable || path.starts_with(&format!("{deliverable}/")))
    };
    let mut findings = Vec::new();
    let mut bound_seen = false;
    for block in declaration_blocks(source, MUTATION_POLICY_MARKER) {
        let mut scope_count = 0usize;
        for entry in &block.entries {
            if entry.payload.starts_with(MUTATION_BOUND_PREFIX) {
                if parse_mutation_bound(entry.payload).is_none() {
                    findings.push(Finding::new(
                        entry.line,
                        1,
                        format!(
                            "{:?} is not a well-formed wall-time bound \
                             (`{MUTATION_BOUND_PREFIX}<N>s — <provenance>`)",
                            entry.payload
                        ),
                    ));
                } else if bound_seen {
                    findings.push(Finding::new(
                        entry.line,
                        1,
                        "declares a second wall-time bound; the per-scope-run bound \
                         must be stated exactly once"
                            .to_owned(),
                    ));
                } else {
                    bound_seen = true;
                }
                continue;
            }
            match parse_mutation_scope(entry.payload) {
                None => findings.push(Finding::new(
                    entry.line,
                    1,
                    format!(
                        "{:?} is not a mutation scope (a repo-relative `.rs` path, \
                         optionally `::<function>`)",
                        entry.payload
                    ),
                )),
                Some(scope) => {
                    scope_count += 1;
                    if !covered(&scope.path) {
                        findings.push(Finding::new(
                            entry.line,
                            1,
                            format!(
                                "mutation scope {:?} lies outside the ticket's declared \
                                 `Deliverable paths:` block",
                                scope.path
                            ),
                        ));
                    }
                }
            }
        }
        if scope_count == 0 {
            findings.push(Finding::new(
                block.marker_line,
                1,
                format!(
                    "`{MUTATION_POLICY_MARKER}` block names no mutation scope; declare \
                     at least one `.rs` path (optionally `::function`) or drop the block"
                ),
            ));
        }
    }
    findings
}

/// The well-formed entries of every `Harness spec:` block in `content`
/// (MAMBO-3-55): the exact specification files the code stage receives
/// verbatim and the verify stage hash-pins. Malformed entries are TKT017
/// intake findings and are never silently honored here — a spec the lint
/// would reject is not a contract the guards enforce.
#[must_use]
pub fn harness_spec_files(content: &str) -> Vec<String> {
    let source = TicketSource::parse(content);
    declaration_blocks(&source, HARNESS_SPEC_MARKER)
        .iter()
        .flat_map(|block| block.entries.iter())
        .filter(|entry| {
            is_repo_relative_path(entry.payload)
                && profile_for_deliverable_path(entry.payload).is_some()
        })
        .map(|entry| entry.payload.to_owned())
        .collect()
}

fn check_harness_spec(source: &TicketSource) -> Vec<Finding> {
    let deliverable_blocks = declaration_blocks(source, DELIVERABLE_PATHS_MARKER);
    let deliverables: Vec<&str> = deliverable_blocks
        .iter()
        .flat_map(|block| block.entries.iter())
        .filter(|entry| is_repo_relative_path(entry.payload))
        .map(|entry| entry.payload)
        .collect();
    let covered = |path: &str| {
        deliverables
            .iter()
            .any(|deliverable| path == *deliverable || path.starts_with(&format!("{deliverable}/")))
    };
    let mut findings = Vec::new();
    for block in declaration_blocks(source, HARNESS_SPEC_MARKER) {
        let mut file_count = 0usize;
        for entry in &block.entries {
            if !is_repo_relative_path(entry.payload)
                || profile_for_deliverable_path(entry.payload).is_none()
            {
                findings.push(Finding::new(
                    entry.line,
                    1,
                    format!(
                        "{:?} is not a shipped specification file (a normalized \
                         repo-relative path mapping to a registered verification \
                         profile)",
                        entry.payload
                    ),
                ));
                continue;
            }
            file_count += 1;
            if !covered(entry.payload) {
                findings.push(Finding::new(
                    entry.line,
                    1,
                    format!(
                        "harness spec file {:?} lies outside the ticket's declared \
                         `Deliverable paths:` block",
                        entry.payload
                    ),
                ));
            }
        }
        if file_count == 0 {
            findings.push(Finding::new(
                block.marker_line,
                1,
                format!(
                    "`{HARNESS_SPEC_MARKER}` block names no specification file; declare \
                     at least one shipped spec path or drop the block"
                ),
            ));
        }
    }
    findings
}

fn check_invariant_stamps(source: &TicketSource) -> Vec<Finding> {
    let mut findings = Vec::new();
    for block in declaration_blocks(source, INVARIANT_STAMP_MARKER) {
        if block.entries.is_empty() {
            findings.push(Finding::new(
                block.marker_line,
                1,
                format!(
                    "`{INVARIANT_STAMP_MARKER}` block stamps no invariant; list one \
                     `INV-<N>` id per line or drop the block"
                ),
            ));
        }
        for entry in &block.entries {
            if !is_invariant_id(entry.payload) {
                findings.push(Finding::new(
                    entry.line,
                    1,
                    format!(
                        "{:?} is not an invariant id of the form `INV-<N>` \
                         (a positive integer, no leading zeros, nothing else \
                         on the line)",
                        entry.payload
                    ),
                ));
            }
        }
    }
    findings
}

fn check_authorized_test_removals(source: &TicketSource) -> Vec<Finding> {
    let mut findings = Vec::new();
    for block in declaration_blocks(source, AUTHORIZED_TEST_REMOVALS_MARKER) {
        if block.entries.is_empty() {
            findings.push(Finding::new(
                block.marker_line,
                1,
                format!(
                    "`{AUTHORIZED_TEST_REMOVALS_MARKER}` block declares no removals; \
                     list one fully qualified test path per line or drop the block"
                ),
            ));
        }
        for entry in &block.entries {
            if !is_qualified_test_path(entry.payload) {
                findings.push(Finding::new(
                    entry.line,
                    1,
                    format!(
                        "{:?} is not a fully qualified test path \
                         (`::`-separated identifier segments)",
                        entry.payload
                    ),
                ));
            }
        }
    }
    findings
}

/// `text` is one authorized skeleton change: a normalized repo-relative
/// Rust source path, `::`, and the single identifier of a `pub` item the
/// shipped skeleton declares. Split at the FIRST `::` — a repo-relative
/// path never contains one, and the item name is one segment, so the cut
/// is unambiguous.
fn skeleton_change_entry(text: &str) -> Option<(&str, &str)> {
    let (path, item) = text.split_once("::")?;
    let named = !item.is_empty() && item.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (is_repo_relative_path(path) && path.ends_with(".rs") && named).then_some((path, item))
}

/// The well-formed entries of every `Authorized skeleton changes:` block
/// in `content` (MAMBO-3-58), each rendered `<path>::<item>` — the exact
/// list the verify stage's skeleton-surface guard consumes. Malformed
/// entries are TKT018 intake findings and are never silently honored
/// here: the guard stays fail-closed on anything the lint would reject.
#[must_use]
pub fn authorized_skeleton_changes(content: &str) -> Vec<String> {
    let source = TicketSource::parse(content);
    declaration_blocks(&source, AUTHORIZED_SKELETON_CHANGES_MARKER)
        .iter()
        .flat_map(|block| block.entries.iter())
        .filter(|entry| skeleton_change_entry(entry.payload).is_some())
        .map(|entry| entry.payload.to_owned())
        .collect()
}

fn check_authorized_skeleton_changes(source: &TicketSource) -> Vec<Finding> {
    let mut findings = Vec::new();
    for block in declaration_blocks(source, AUTHORIZED_SKELETON_CHANGES_MARKER) {
        if block.entries.is_empty() {
            findings.push(Finding::new(
                block.marker_line,
                1,
                format!(
                    "`{AUTHORIZED_SKELETON_CHANGES_MARKER}` block authorizes no change; \
                     name one shipped skeleton item per line or drop the block"
                ),
            ));
        }
        for entry in &block.entries {
            if skeleton_change_entry(entry.payload).is_none() {
                findings.push(Finding::new(
                    entry.line,
                    1,
                    format!(
                        "{:?} does not name a shipped skeleton item \
                         (`<repo-relative .rs path>::<item name>`)",
                        entry.payload
                    ),
                ));
            }
        }
    }
    findings
}

fn check_deliverable_paths(source: &TicketSource) -> Vec<Finding> {
    let mut findings = Vec::new();
    for block in declaration_blocks(source, DELIVERABLE_PATHS_MARKER) {
        if block.entries.is_empty() {
            findings.push(Finding::new(
                block.marker_line,
                1,
                format!(
                    "`{DELIVERABLE_PATHS_MARKER}` block declares no paths; \
                     list one repo-relative path per line or drop the block"
                ),
            ));
        }
        for entry in &block.entries {
            if !is_repo_relative_path(entry.payload) {
                findings.push(Finding::new(
                    entry.line,
                    1,
                    format!("{:?} is not a normalized repo-relative path", entry.payload),
                ));
                continue;
            }
            if profile_for_deliverable_path(entry.payload).is_none() {
                findings.push(Finding::new(
                    entry.line,
                    1,
                    format!(
                        "deliverable path {:?} maps to no registered verification \
                         profile (ADR-0013: no profile, no admission)",
                        entry.payload
                    ),
                ));
            }
        }
    }
    findings
}

/// SALSA-3-30 (gap ledger row #46): a deterministic publish guard proved it
/// accretes false-positive classes unless validated against the live
/// corpus it polices, and AI review cannot be relied on to catch that
/// class. Every ticket whose `Required change` section names a
/// [`GUARD_SOURCE_PATHS`] path must therefore also declare, in its
/// `Acceptance criteria` section, a named corpus-validation test —
/// detected lexically and fail-closed: the literal token `corpus` plus
/// at least one backtick-quoted name. Neither clause inspects the
/// ticket's prose for meaning beyond that; a ticket that merely
/// discusses a guard path (rather than naming it in scope) is
/// unaffected because only the `Required change` section is scanned.
fn check_guard_corpus_validation(source: &TicketSource) -> Vec<Finding> {
    let Some((_, required_change)) = source.section_content("Required change") else {
        return Vec::new(); // TKT006 owns a missing/duplicate section.
    };
    let touched = GUARD_SOURCE_PATHS.iter().find_map(|&path| {
        required_change.iter().find_map(|line| {
            line.text.find(path).map(|byte_offset| {
                let column = line.text[..byte_offset].chars().count() + 1;
                (line.number, column, path)
            })
        })
    });
    let Some((line, column, guard_path)) = touched else {
        return Vec::new(); // No configured guard path named in scope.
    };
    let Some((_, criteria)) = source.section_content("Acceptance criteria") else {
        return Vec::new(); // TKT006 owns a missing/duplicate section.
    };
    let has_corpus_token = criteria
        .iter()
        .any(|criterion| line_has_word(criterion.text, "corpus"));
    let has_named_test = criteria.iter().any(|criterion| {
        backtick_spans(criterion.text)
            .iter()
            .any(|(_, span)| !span.is_empty())
    });
    if has_corpus_token && has_named_test {
        return Vec::new();
    }
    vec![Finding::new(
        line,
        column,
        format!(
            "scope names guard path {guard_path:?} (gap ledger row #46); the \
             Acceptance criteria section must also state `corpus` and name, in \
             backticks, the required unit test that asserts the guard refuses \
             nothing in the tracked corpus"
        ),
    )]
}

/// Whether `word` (already lowercase ASCII) appears as a case-insensitive
/// whole word (a maximal ASCII-alphabetic run) in `text` (TKT020's
/// `corpus` token check).
fn line_has_word(text: &str, word: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if !chars[index].is_ascii_alphabetic() {
            index += 1;
            continue;
        }
        let mut end = index;
        while chars.get(end).is_some_and(char::is_ascii_alphabetic) {
            end += 1;
        }
        if chars[index..end]
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .eq(word.chars())
        {
            return true;
        }
        index = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFORMING: &str = "\
# SALSA-9-99 — Test ticket

**Sprint:** 9 / W9 · **Priority:** P0 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** none.

**Spec basis:** test fixture.

## 1. Why

Because.

## 2. Required change

Change `crates/contracts/src/lib.rs:1`.

## 3. Acceptance criteria

- [ ] One criterion.

## 4. Out of scope

Everything else.

## 5. Permitted new dependencies

None.

## 6. Live seams

None. This fixture stubs no external boundary.
";

    fn rules_fired(content: &str) -> Vec<&'static str> {
        lint_ticket(content).into_iter().map(|v| v.rule).collect()
    }

    #[test]
    fn conforming_ticket_yields_no_violations() {
        assert_eq!(lint_ticket(CONFORMING), Vec::new());
    }

    #[test]
    fn empty_input_reports_whole_file_rules() {
        let fired = rules_fired("");
        for rule in ["TKT001", "TKT002", "TKT004", "TKT005", "TKT006"] {
            assert!(fired.contains(&rule), "{rule} missing from {fired:?}");
        }
    }

    #[test]
    fn tkt001_accepts_direct_marker_suffix() {
        let content = CONFORMING.replacen(
            "# SALSA-9-99 — Test ticket",
            "# SALSA-9-99 — Test ticket *(direct)*",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt001_accepts_mambo_prefix() {
        let content = CONFORMING.replacen(
            "# SALSA-9-99 — Test ticket",
            "# MAMBO-9-99 — Test ticket",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt001_rejects_non_numeric_mambo_ticket_id() {
        let content = CONFORMING.replacen("# SALSA-9-99", "# MAMBO-ix-99", 1);
        assert!(rules_fired(&content).contains(&"TKT001"));
    }

    #[test]
    fn tkt001_rejects_hyphen_instead_of_em_dash() {
        let content = CONFORMING.replacen(
            "# SALSA-9-99 — Test ticket",
            "# SALSA-9-99 - Test ticket",
            1,
        );
        let violations = lint_ticket(&content);
        assert_eq!(violations[0].rule, "TKT001");
        assert_eq!((violations[0].line, violations[0].column), (1, 1));
    }

    #[test]
    fn tkt001_rejects_non_numeric_ticket_id() {
        let content = CONFORMING.replacen("SALSA-9-99", "SALSA-ix-99", 1);
        assert!(rules_fired(&content).contains(&"TKT001"));
    }

    #[test]
    fn tkt002_reports_missing_key() {
        let content = CONFORMING.replacen("**Effort:** S · ", "", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT002").unwrap();
        assert!(finding.message.contains("**Effort:**"));
        assert_eq!((finding.line, finding.column), (1, 1));
    }

    #[test]
    fn tkt002_reports_duplicate_key() {
        let content = CONFORMING.replacen(
            "**Depends on:** none.",
            "**Sprint:** again\n\n**Depends on:** none.",
            1,
        );
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT002").unwrap();
        assert!(finding.message.contains("more than once"));
        assert_eq!(finding.line, 6);
    }

    #[test]
    fn tkt002_reports_misordered_keys() {
        let content = CONFORMING.replacen(
            "**Sprint:** 9 / W9 · **Priority:** P0",
            "**Priority:** P0 · **Sprint:** 9 / W9",
            1,
        );
        let violations = lint_ticket(&content);
        assert!(
            violations
                .iter()
                .any(|v| v.rule == "TKT002" && v.message.contains("out of order"))
        );
    }

    #[test]
    fn tkt003_accepts_wrapped_merged_with_parenthetical() {
        let content = CONFORMING.replacen("\nPROPOSED\n", "\nMERGED (abc1234; notes)\n", 1);
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt003_rejects_unknown_status_word() {
        let content = CONFORMING.replacen("\nPROPOSED\n", "\nSHIPPED\n", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT003").unwrap();
        assert!(finding.message.contains("SHIPPED"));
    }

    #[test]
    fn tkt003_silent_when_status_key_missing() {
        let content = CONFORMING.replacen("**Status:**\nPROPOSED", "", 1);
        let fired = rules_fired(&content);
        assert!(fired.contains(&"TKT002"));
        assert!(!fired.contains(&"TKT003"));
    }

    #[test]
    fn tkt004_rejects_missing_depends_on() {
        let content = CONFORMING.replacen("**Depends on:** none.\n\n", "", 1);
        assert!(rules_fired(&content).contains(&"TKT004"));
    }

    #[test]
    fn tkt004_rejects_empty_same_line_value() {
        let content = CONFORMING.replacen("**Depends on:** none.", "**Depends on:**", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT004").unwrap();
        assert!(finding.message.contains("no value"));
        assert_eq!(finding.line, 6);
    }

    #[test]
    fn tkt005_rejects_spec_basis_before_depends_on() {
        let content = CONFORMING.replacen(
            "**Depends on:** none.\n\n**Spec basis:** test fixture.",
            "**Spec basis:** test fixture.\n\n**Depends on:** none.",
            1,
        );
        let violations = lint_ticket(&content);
        assert!(
            violations
                .iter()
                .any(|v| v.rule == "TKT005" && v.message.contains("after"))
        );
    }

    #[test]
    fn tkt006_reports_each_missing_section() {
        let content = CONFORMING.replacen("## 4. Out of scope\n\nEverything else.\n\n", "", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT006").unwrap();
        assert!(finding.message.contains("Out of scope"));
    }

    #[test]
    fn tkt006_reports_duplicate_section() {
        let content = format!("{CONFORMING}\n## 6. Why\n\nAgain.\n");
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT006").unwrap();
        assert!(finding.message.contains("more than once"));
    }

    #[test]
    fn tkt006_accepts_heading_suffix_and_extra_sections() {
        let content = CONFORMING.replacen(
            "## 1. Why\n",
            "## 1. Why — a live defect, not a hypothetical\n\nText.\n\n\
             ## 1b. Verified facts (build against these)\n",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt006_does_not_match_why_prefix_of_longer_word() {
        let content = CONFORMING.replacen("## 1. Why\n", "## 1. Whyever\n", 1);
        let violations = lint_ticket(&content);
        assert!(
            violations
                .iter()
                .any(|v| v.rule == "TKT006" && v.message.contains("\"Why\""))
        );
    }

    #[test]
    fn tkt007_reports_out_of_order_sections() {
        let content = CONFORMING
            .replacen("## 4. Out of scope", "## 4. Permitted new dependencies", 1)
            .replacen("## 5. Permitted new dependencies", "## 5. Out of scope", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT007").unwrap();
        assert!(finding.message.contains("out of order"));
    }

    #[test]
    fn tkt008_accepts_ordered_list_checkbox() {
        let content = CONFORMING.replacen("- [ ] One criterion.", "1. [x] One criterion.", 1);
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt008_rejects_criteria_without_checkboxes() {
        let content = CONFORMING.replacen("- [ ] One criterion.", "1. One criterion.", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT008").unwrap();
        assert!(finding.message.contains("checkbox"));
    }

    #[test]
    fn tkt008_silent_when_section_missing() {
        let content = CONFORMING.replacen(
            "## 3. Acceptance criteria\n\n- [ ] One criterion.\n\n",
            "",
            1,
        );
        let fired = rules_fired(&content);
        assert!(fired.contains(&"TKT006"));
        assert!(!fired.contains(&"TKT008"));
    }

    #[test]
    fn tkt009_rejects_empty_out_of_scope() {
        let content = CONFORMING.replacen("Everything else.\n", "\n", 1);
        let violations = lint_ticket(&content);
        assert!(violations.iter().any(|v| v.rule == "TKT009"));
    }

    #[test]
    fn tkt010_accepts_single_amendment() {
        let content = CONFORMING.replacen(
            "PROPOSED\n",
            "PROPOSED\n(amended 2026-11-29 after discovery — see the report)\n",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt010_rejects_second_amendment() {
        let content = CONFORMING.replacen(
            "Because.",
            "(amended 2026-11-28 once)\nBecause.\n(amended 2026-11-29 twice)",
            1,
        );
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT010").unwrap();
        assert!(finding.message.contains("more than one amendment"));
    }

    #[test]
    fn tkt011_accepts_valid_citation_forms_and_non_citations() {
        let content = CONFORMING.replacen(
            "Because.",
            "See `crates/intake/src/lib.rs:62-80`, `lib.rs:207`, \
             `127.0.0.1:9070`, `restatedev/restate:1.8.1`, and `sha256:0a1b`.",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt011_rejects_malformed_citation_tail() {
        let content = CONFORMING.replacen("Because.", "See `src/lib.rs:12:5`.", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT011").unwrap();
        assert!(finding.message.contains("src/lib.rs:12:5"));
        assert_eq!(finding.line, 12);
    }

    #[test]
    fn tkt011_ignores_spans_inside_code_fences() {
        let content = CONFORMING.replacen(
            "Because.",
            "Because.\n\n```text\n`src/lib.rs:12:5`\n## Not a heading\n```",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn malformed_structure_still_evaluates_independent_rules() {
        // Break the title, drop a metadata key, remove checkboxes, and
        // empty Out of scope all at once: every rule still reports.
        let content = CONFORMING
            .replacen("# SALSA-9-99 — Test ticket", "MAMBO title", 1)
            .replacen("**Effort:** S · ", "", 1)
            .replacen("- [ ] One criterion.", "1. One criterion.", 1)
            .replacen("Everything else.\n", "\n", 1);
        let fired = rules_fired(&content);
        for rule in ["TKT001", "TKT002", "TKT008", "TKT009"] {
            assert!(fired.contains(&rule), "{rule} missing from {fired:?}");
        }
    }

    #[test]
    fn violations_sorted_by_line_column_then_rule_id() {
        let content = CONFORMING
            .replacen("# SALSA-9-99 — Test ticket", "bad title", 1)
            .replacen("**Effort:** S · ", "", 1);
        let violations = lint_ticket(&content);
        let keys: Vec<(usize, usize, &str)> = violations
            .iter()
            .map(|v| (v.line, v.column, v.rule))
            .collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted);
        // Same location (1:1): rule-id order breaks the tie.
        assert_eq!(violations[0].rule, "TKT001");
        assert_eq!(violations[1].rule, "TKT002");
    }

    const LIVE_SEAMS_FIXTURE: &str =
        "## 6. Live seams\n\nNone. This fixture stubs no external boundary.\n";

    #[test]
    fn tkt012_rejects_missing_section_at_or_above_the_cutoff() {
        let content = CONFORMING.replacen(LIVE_SEAMS_FIXTURE, "", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT012").unwrap();
        assert!(finding.message.contains("no `##` heading"));
        assert_eq!((finding.line, finding.column), (1, 1));
        assert!(finding.remedy.contains("## Live seams"));
    }

    #[test]
    fn tkt012_silent_below_the_cutoff() {
        // A phase-6 ticket (recorded history) without the section is clean.
        let content = CONFORMING
            .replacen("# SALSA-9-99", "# MAMBO-6-99", 1)
            .replacen(LIVE_SEAMS_FIXTURE, "", 1);
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt012_rejects_empty_section() {
        let content =
            CONFORMING.replacen("None. This fixture stubs no external boundary.\n", "\n", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT012").unwrap();
        assert!(finding.message.contains("empty"));
    }

    #[test]
    fn tkt012_rejects_bare_none_without_justification() {
        let content =
            CONFORMING.replacen("None. This fixture stubs no external boundary.", "None.", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT012").unwrap();
        assert!(finding.message.contains("justification"));
    }

    #[test]
    fn tkt012_accepts_a_seam_list() {
        let content = CONFORMING.replacen(
            "None. This fixture stubs no external boundary.",
            "- Payments API (offline tests stub the HTTP client) — \
             `scripts/live-payments-check.sh`.\n\
             - Realtime channel auth — `scripts/live-realtime-check.sh`.",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt012_accepts_justified_none() {
        // The baseline fixture itself is the justified-`None.` case.
        assert_eq!(lint_ticket(CONFORMING), Vec::new());
    }

    #[test]
    fn tkt012_reports_duplicate_section() {
        let content = format!("{CONFORMING}\n## 7. Live seams\n\nAgain.\n");
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT012").unwrap();
        assert!(finding.message.contains("more than once"));
    }

    #[test]
    fn tkt012_rejects_section_before_permitted_new_dependencies() {
        let content = CONFORMING.replacen(LIVE_SEAMS_FIXTURE, "", 1).replacen(
            "## 5. Permitted new dependencies",
            "## 5. Live seams\n\nNone. This fixture stubs no external boundary.\n\n\
                 ## 6. Permitted new dependencies",
            1,
        );
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT012").unwrap();
        assert!(finding.message.contains("after"));
    }

    #[test]
    fn tkt012_silent_when_the_title_does_not_parse() {
        let content = CONFORMING
            .replacen("# SALSA-9-99 — Test ticket", "no title", 1)
            .replacen(LIVE_SEAMS_FIXTURE, "", 1);
        let fired = rules_fired(&content);
        assert!(fired.contains(&"TKT001"));
        assert!(!fired.contains(&"TKT012"));
    }

    // --- TKT013 (MAMBO-6-09) ------------------------------------------------

    /// The gap #99 AC9 shape: an unsourced `$5.00` session ceiling in an
    /// acceptance criterion.
    const UNSOURCED_CEILING: &str =
        "- [ ] The session MUST stop spending at a $5.00 per-session ceiling.";

    #[test]
    fn tkt013_rejects_untagged_currency_amount() {
        let content = CONFORMING.replacen("- [ ] One criterion.", UNSOURCED_CEILING, 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT013").unwrap();
        assert!(finding.message.contains("`$5.00`"), "{finding:?}");
        assert!(
            finding
                .remedy
                .contains("operator-overridable configuration")
        );
        assert_eq!(violations.len(), 1, "exactly TKT013 fires: {violations:?}");
    }

    #[test]
    fn tkt013_rejects_untagged_usd_amount() {
        let content = CONFORMING.replacen("Because.", "The run stops at 5 USD.", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT013").unwrap();
        assert!(finding.message.contains("`5 USD`"), "{finding:?}");
    }

    #[test]
    fn tkt013_rejects_untagged_keyword_adjacent_number() {
        let content = CONFORMING.replacen("Because.", "The session timeout is 300 seconds.", 1);
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT013").unwrap();
        assert!(finding.message.contains("`300`"), "{finding:?}");
    }

    #[test]
    fn tkt013_accepts_operator_stated_tag_in_the_same_sentence() {
        let content = CONFORMING.replacen(
            "- [ ] One criterion.",
            "- [ ] The session MUST stop spending at a $5.00 per-session ceiling \
             (operator-stated: 2026-12-06 operator ruling).",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt013_accepts_unratified_derived_tag_while_status_is_proposed() {
        // The derivation's own numbers and keywords are exempt with it.
        let content = CONFORMING.replacen(
            "- [ ] One criterion.",
            "- [ ] Stop at a $5.00 per-session ceiling (derived: one session's \
             share of the $100/7-day key budget).",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt013_rejects_derived_tag_without_ratification_once_status_leaves_proposed() {
        let content = CONFORMING
            .replacen("\nPROPOSED\n", "\nBUILDING\n", 1)
            .replacen(
                "- [ ] One criterion.",
                "- [ ] Stop at a $5.00 ceiling (derived: from the weekly key budget).",
                1,
            );
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT013").unwrap();
        assert!(finding.message.contains("**Ratified:**"), "{finding:?}");
        assert_eq!((finding.line, finding.column), (1, 1));
    }

    #[test]
    fn tkt013_accepts_derived_tag_with_a_ratification_line() {
        // The ratification line restates the approved limit without
        // re-tripping the rule.
        let content = CONFORMING
            .replacen("\nPROPOSED\n", "\nBUILDING\n", 1)
            .replacen(
                "Because.",
                "Stop at a $5.00 ceiling (derived: from the weekly key budget).\n\n\
                 **Ratified:** operator, 2026-12-06 — approved the $5.00 \
                 per-session ceiling.",
                1,
            );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt013_rejects_a_ratification_line_without_a_value() {
        let content = CONFORMING
            .replacen("\nPROPOSED\n", "\nBUILDING\n", 1)
            .replacen(
                "Because.",
                "Stop at a $5.00 ceiling (derived: from the weekly key budget).\n\n\
                 **Ratified:**",
                1,
            );
        let violations = lint_ticket(&content);
        assert!(
            violations
                .iter()
                .any(|v| v.rule == "TKT013" && v.message.contains("**Ratified:**")),
            "{violations:?}"
        );
    }

    #[test]
    fn tkt013_does_not_trip_on_versions_ports_line_numbers_test_counts_or_ids() {
        let content = CONFORMING.replacen(
            "Because.",
            "Upgrade restate to 1.8.1, listening on 127.0.0.1:9070 and port 8080. \
             All 214 offline tests pass on lines 62-80 as of 2026-12-06. \
             Rules TKT012 and TKT013 apply to MAMBO-7-01.",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt013_does_not_scan_inline_code_or_fenced_blocks() {
        let content = CONFORMING.replacen(
            "Because.",
            "Override `SPEND_CUTOFF_USD` (documented default `$5.00`).\n\n\
             ```text\nbudget cap: $40.00 USD\n```",
            1,
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt013_silent_below_the_cutoff() {
        // A phase-6 ticket (recorded history) keeps its untagged numbers.
        let content = CONFORMING
            .replacen("# SALSA-9-99", "# MAMBO-6-99", 1)
            .replacen("- [ ] One criterion.", UNSOURCED_CEILING, 1);
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt013_silent_when_the_title_does_not_parse() {
        let content = CONFORMING
            .replacen("# SALSA-9-99 — Test ticket", "no title", 1)
            .replacen("- [ ] One criterion.", UNSOURCED_CEILING, 1);
        let fired = rules_fired(&content);
        assert!(fired.contains(&"TKT001"));
        assert!(!fired.contains(&"TKT013"));
    }

    /// A conforming ticket carrying both optional test-integrity blocks
    /// (MAMBO-3-50): well-formed blocks add no violations.
    fn with_integrity_blocks(removals: &str, deliverables: &str) -> String {
        CONFORMING.replacen(
            "## 4. Out of scope",
            &format!(
                "{AUTHORIZED_TEST_REMOVALS_MARKER}\n{removals}\n\
                 {DELIVERABLE_PATHS_MARKER}\n{deliverables}\n## 4. Out of scope"
            ),
            1,
        )
    }

    #[test]
    fn tkt014_and_tkt015_accept_well_formed_blocks() {
        let content = with_integrity_blocks(
            "- machine::tests::old_test_name\n- lonely_test\n",
            "- crates/contracts/src/ticket_lint.rs\n- config/verification-profiles.v1.toml\n\
             - docs/reports/topic.md\n",
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt014_rejects_a_malformed_removal_entry_and_an_empty_block() {
        // AC6 (first half): a malformed `Authorized test removals:` entry
        // is an intake finding naming its line.
        let content = with_integrity_blocks(
            "- machine::tests::old test name\n",
            "- crates/contracts/src/lib.rs\n",
        );
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT014").unwrap();
        assert!(
            finding.message.contains("not a fully qualified test path"),
            "{}",
            finding.message
        );
        assert!(finding.message.contains("old test name"));
        assert!(finding.line > 1, "entry line is named, not the whole file");

        let empty = CONFORMING.replacen(
            "## 4. Out of scope",
            &format!("{AUTHORIZED_TEST_REMOVALS_MARKER}\n\n## 4. Out of scope"),
            1,
        );
        let violations = lint_ticket(&empty);
        let finding = violations.iter().find(|v| v.rule == "TKT014").unwrap();
        assert!(finding.message.contains("declares no removals"));
    }

    #[test]
    fn tkt015_rejects_an_unmapped_deliverable_path() {
        // AC6 (second half): a deliverable path mapping to no registered
        // profile is a fail-closed intake finding.
        let content = with_integrity_blocks(
            "- machine::tests::old_test_name\n",
            "- vendor/service.cpp\n",
        );
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT015").unwrap();
        assert!(
            finding
                .message
                .contains("maps to no registered verification profile"),
            "{}",
            finding.message
        );
        assert!(finding.message.contains("vendor/service.cpp"));
        assert!(finding.remedy.contains("ADR-0013"));
    }

    #[test]
    fn tkt015_rejects_malformed_paths_and_empty_blocks() {
        let content = with_integrity_blocks(
            "- machine::tests::old_test_name\n",
            "- /absolute/path.rs\n- ../escape.md\n",
        );
        let fired: Vec<_> = lint_ticket(&content)
            .into_iter()
            .filter(|v| v.rule == "TKT015")
            .collect();
        assert_eq!(fired.len(), 2, "{fired:?}");
        assert!(
            fired
                .iter()
                .all(|v| v.message.contains("not a normalized repo-relative path"))
        );

        let empty = CONFORMING.replacen(
            "## 4. Out of scope",
            &format!("{DELIVERABLE_PATHS_MARKER}\n\n## 4. Out of scope"),
            1,
        );
        let violations = lint_ticket(&empty);
        assert!(violations.iter().any(|v| v.rule == "TKT015"));
    }

    #[test]
    fn integrity_block_parsers_return_only_well_formed_entries() {
        let content = with_integrity_blocks(
            "- machine::tests::kept\n- broken entry\n",
            "- crates/contracts/src/lib.rs\n- /absolute.rs\n",
        );
        assert_eq!(
            authorized_test_removals(&content),
            vec!["machine::tests::kept".to_owned()]
        );
        assert_eq!(
            deliverable_paths(&content),
            vec!["crates/contracts/src/lib.rs".to_owned()]
        );
        // Absent blocks parse to empty lists; prose mentioning the marker
        // in backticks never opens a block.
        assert!(authorized_test_removals(CONFORMING).is_empty());
        assert!(
            authorized_test_removals(
                "see the `Authorized test removals:` section\n- not::an::entry\n"
            )
            .is_empty()
        );
    }

    /// Ticket text whose integrity blocks also carry a mutation policy
    /// (MAMBO-3-51), inserted before the Out-of-scope heading.
    fn with_mutation_policy(deliverables: &str, policy: &str) -> String {
        CONFORMING.replacen(
            "## 4. Out of scope",
            &format!(
                "{DELIVERABLE_PATHS_MARKER}\n{deliverables}\n\
                 {MUTATION_POLICY_MARKER}\n{policy}\n## 4. Out of scope"
            ),
            1,
        )
    }

    /// MAMBO-3-55: a ticket carrying both declaration blocks — the
    /// deliverable paths the spec targets, and the shipped spec files.
    fn with_harness_spec(deliverables: &str, spec: &str) -> String {
        CONFORMING.replacen(
            "## 4. Out of scope",
            &format!(
                "{DELIVERABLE_PATHS_MARKER}\n{deliverables}\n\
                 {HARNESS_SPEC_MARKER}\n{spec}\n## 4. Out of scope"
            ),
            1,
        )
    }

    #[test]
    fn tkt016_accepts_a_well_formed_mutation_policy() {
        let content = with_mutation_policy(
            "- crates/contracts/src/ticket_lint.rs\n",
            "- crates/contracts/src/ticket_lint.rs\n\
             - crates/contracts/src/ticket_lint.rs::mutation_policy\n\
             - wall-time bound: 300s — measured 90s locally, 3x headroom\n",
        );
        assert_eq!(lint_ticket(&content), Vec::new());
        let policy = mutation_policy(&content).unwrap();
        assert_eq!(policy.scopes.len(), 2);
        assert_eq!(policy.scopes[0].path, "crates/contracts/src/ticket_lint.rs");
        assert_eq!(policy.scopes[0].function, None);
        assert_eq!(
            policy.scopes[1].function.as_deref(),
            Some("mutation_policy")
        );
        assert_eq!(policy.wall_time_secs, Some(300));
    }

    #[test]
    fn tkt016_rejects_a_scope_outside_declared_deliverable_paths() {
        // AC5 (first half): a policy path outside the ticket's declared
        // deliverable paths is a fail-closed intake finding.
        let content = with_mutation_policy(
            "- crates/contracts/src/ticket_lint.rs\n",
            "- crates/orchestration/src/lib.rs\n",
        );
        let violations = lint_ticket(&content);
        let finding = violations.iter().find(|v| v.rule == "TKT016").unwrap();
        assert!(
            finding.message.contains("outside the ticket's declared"),
            "{}",
            finding.message
        );
        assert!(finding.message.contains("crates/orchestration/src/lib.rs"));
    }

    #[test]
    fn tkt016_rejects_unparseable_scope_lines_bad_bounds_and_empty_blocks() {
        // AC5 (second half): an unparseable scope line is an intake finding.
        let content = with_mutation_policy(
            "- crates/contracts/src/ticket_lint.rs\n",
            "- not a scope at all\n\
             - crates/contracts/src/ticket_lint.rs::not-an-identifier\n\
             - wall-time bound: fast — trust me\n\
             - wall-time bound: 60s — measured\n\
             - wall-time bound: 90s — measured again\n",
        );
        let violations = lint_ticket(&content);
        let messages: Vec<&str> = violations
            .iter()
            .filter(|v| v.rule == "TKT016")
            .map(|v| v.message.as_str())
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("not a mutation scope") && m.contains("not a scope at all")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("not a mutation scope") && m.contains("not-an-identifier")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("not a well-formed wall-time bound")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("second wall-time bound")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("names no mutation scope")),
            "{messages:?}"
        );

        // An empty block is a finding too.
        let empty = with_mutation_policy("- crates/contracts/src/ticket_lint.rs\n", "");
        assert!(
            lint_ticket(&empty)
                .iter()
                .any(|v| v.rule == "TKT016" && v.message.contains("names no mutation scope"))
        );
    }

    #[test]
    fn mutation_policy_parser_returns_only_well_formed_entries() {
        let content = with_mutation_policy(
            "- crates/contracts/src/ticket_lint.rs\n",
            "- crates/contracts/src/ticket_lint.rs\n\
             - broken entry\n\
             - wall-time bound: nonsense\n",
        );
        let policy = mutation_policy(&content).unwrap();
        assert_eq!(
            policy.scopes.len(),
            1,
            "malformed entries are never honored"
        );
        assert_eq!(
            policy.wall_time_secs, None,
            "malformed bounds are never honored"
        );
        // Absent section parses to None (plane skipped); prose citing the
        // marker in backticks never opens a block.
        assert!(mutation_policy(CONFORMING).is_none());
        assert!(mutation_policy("see the `Mutation policy:` section\n- a.rs\n").is_none());
    }

    /// MAMBO-3-55 (ticket convention): a `Harness spec:` block naming
    /// shipped spec files inside the ticket's deliverable paths lints
    /// clean and parses to exactly those files.
    #[test]
    fn tkt017_accepts_a_well_formed_harness_spec_block() {
        let content = with_harness_spec(
            "- crates/contracts/src/ticket_lint.rs\n- crates/demo/tests\n",
            "- crates/demo/tests/spec_widget.rs\n- crates/demo/tests/spec_router.rs\n",
        );
        assert_eq!(lint_ticket(&content), Vec::new());
        assert_eq!(
            harness_spec_files(&content),
            vec![
                "crates/demo/tests/spec_widget.rs".to_owned(),
                "crates/demo/tests/spec_router.rs".to_owned(),
            ]
        );
    }

    #[test]
    fn tkt017_refuses_malformed_undeclared_and_empty_harness_specs() {
        let outside = with_harness_spec(
            "- crates/contracts/src/ticket_lint.rs\n",
            "- crates/demo/tests/spec_widget.rs\n",
        );
        let findings = lint_ticket(&outside);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule, "TKT017");
        assert!(
            findings[0]
                .message
                .contains("outside the ticket's declared"),
            "{:?}",
            findings[0].message
        );

        let malformed = with_harness_spec("- crates/demo/tests\n", "- ../escape.rs\n");
        let findings = lint_ticket(&malformed);
        assert_eq!(findings.len(), 2, "{findings:?}");
        assert!(findings.iter().all(|finding| finding.rule == "TKT017"));
        assert!(
            findings
                .iter()
                .any(|finding| finding.message.contains("names no specification file"))
        );
        assert!(
            harness_spec_files(&malformed).is_empty(),
            "a lint-refused entry is never honored as a shipped spec"
        );

        let empty = with_harness_spec("- crates/demo/tests\n", "");
        let findings = lint_ticket(&empty);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule, "TKT017");
    }

    /// MAMBO-3-55 AC3 (lint half): a ticket without the section is
    /// unchanged — no rule fires and nothing is declared.
    #[test]
    fn tickets_without_a_harness_spec_section_are_unaffected() {
        assert_eq!(lint_ticket(CONFORMING), Vec::new());
        assert!(harness_spec_files(CONFORMING).is_empty());
        assert!(
            harness_spec_files("see the `Harness spec:` section\n- a.rs\n").is_empty(),
            "prose citing the marker in backticks never opens a block"
        );
    }

    /// MAMBO-3-66: a ticket carrying the optional invariant stamp block.
    fn with_invariant_stamps(stamps: &str) -> String {
        CONFORMING.replacen(
            "## 4. Out of scope",
            &format!("{INVARIANT_STAMP_MARKER}\n{stamps}\n## 4. Out of scope"),
            1,
        )
    }

    /// MAMBO-3-58: a ticket carrying the authorized-skeleton-changes
    /// block, the escape hatch the skeleton-surface guard honors.
    fn with_authorized_skeleton_changes(entries: &str) -> String {
        CONFORMING.replacen(
            "## 4. Out of scope",
            &format!("{AUTHORIZED_SKELETON_CHANGES_MARKER}\n{entries}\n## 4. Out of scope"),
            1,
        )
    }

    /// MAMBO-3-66 AC4: a well-formed `Invariants:` block lints clean and
    /// parses to exactly the stamped ids, in source order, supporting both
    /// unpadded (`INV-2`) and two-digit zero-padded (`INV-01`, matching PRD005)
    /// forms verbatim.
    #[test]
    fn tkt018_accepts_a_well_formed_invariant_stamp_block() {
        let content = with_invariant_stamps("- INV-01\n- INV-2\n- INV-10\n");
        assert_eq!(lint_ticket(&content), Vec::new());
        assert_eq!(
            stamped_invariants(&content),
            vec!["INV-01".to_owned(), "INV-2".to_owned(), "INV-10".to_owned()]
        );
    }

    /// MAMBO-3-66 AC4: a bad id shape and an empty block are intake
    /// findings, and a refused entry is never honored as a stamp.
    #[test]
    fn tkt018_refuses_bad_id_shapes_and_an_empty_block() {
        for bad in [
            "INV-0",
            "INV-00",
            "INV-001",
            "INV-010",
            "INV-+1",
            "INV-",
            "INV-1: the claim",
            "inv-1",
            "1",
        ] {
            let content = with_invariant_stamps(&format!("- {bad}\n"));
            let findings = lint_ticket(&content);
            assert_eq!(findings.len(), 1, "{bad:?}: {findings:?}");
            assert_eq!(findings[0].rule, "TKT018");
            assert!(
                findings[0].message.contains("is not an invariant id"),
                "{:?}",
                findings[0].message
            );
            assert!(
                stamped_invariants(&content).is_empty(),
                "{bad:?} must never be honored as a stamp"
            );
        }

        let empty = with_invariant_stamps("");
        let findings = lint_ticket(&empty);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule, "TKT018");
        assert!(
            findings[0].message.contains("stamps no invariant"),
            "{:?}",
            findings[0].message
        );
    }

    /// MAMBO-3-66 AC3 (lint half): a ticket without the block is
    /// unchanged — no rule fires and nothing is stamped.
    #[test]
    fn tickets_without_an_invariants_section_are_unaffected() {
        assert_eq!(lint_ticket(CONFORMING), Vec::new());
        assert!(stamped_invariants(CONFORMING).is_empty());
        assert!(
            stamped_invariants("see the `Invariants:` section\n- INV-1\n").is_empty(),
            "prose citing the marker in backticks never opens a block"
        );
    }

    /// MAMBO-3-58 AC3 (lint half): a block naming shipped skeleton items
    /// lints clean and parses to exactly those entries.
    #[test]
    fn tkt019_accepts_well_formed_authorized_skeleton_changes() {
        let content = with_authorized_skeleton_changes(
            "- crates/demo/src/widget.rs::build\n- crates/demo/src/widget.rs::Widget\n",
        );
        assert_eq!(lint_ticket(&content), Vec::new());
        assert_eq!(
            authorized_skeleton_changes(&content),
            vec![
                "crates/demo/src/widget.rs::build".to_owned(),
                "crates/demo/src/widget.rs::Widget".to_owned(),
            ]
        );
    }

    #[test]
    fn tkt019_refuses_malformed_and_empty_authorized_skeleton_changes() {
        for malformed in [
            "- crates/demo/src/widget.rs\n",
            "- ../escape.rs::build\n",
            "- crates/demo/src/widget.md::build\n",
            "- crates/demo/src/widget.rs::Widget::build\n",
            "- crates/demo/src/widget.rs::\n",
        ] {
            let content = with_authorized_skeleton_changes(malformed);
            let findings = lint_ticket(&content);
            assert_eq!(findings.len(), 1, "{malformed:?} -> {findings:?}");
            assert_eq!(findings[0].rule, "TKT019");
            assert!(
                findings[0]
                    .message
                    .contains("does not name a shipped skeleton item"),
                "{:?}",
                findings[0].message
            );
            assert!(
                authorized_skeleton_changes(&content).is_empty(),
                "a lint-refused entry is never honored as an authorization"
            );
        }

        let empty = with_authorized_skeleton_changes("");
        let findings = lint_ticket(&empty);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule, "TKT019");
        assert!(
            findings[0].message.contains("authorizes no change"),
            "{:?}",
            findings[0].message
        );
    }

    /// MAMBO-3-58 AC4 (lint half): a ticket without the section is
    /// unchanged — no rule fires and nothing is authorized.
    #[test]
    fn tickets_without_an_authorized_skeleton_changes_section_are_unaffected() {
        assert_eq!(lint_ticket(CONFORMING), Vec::new());
        assert!(authorized_skeleton_changes(CONFORMING).is_empty());
        assert!(
            authorized_skeleton_changes(
                "see the `Authorized skeleton changes:` section\n- a.rs::b\n"
            )
            .is_empty(),
            "prose citing the marker in backticks never opens a block"
        );
    }

    #[test]
    fn deliverable_profile_mapping_is_shipped_for_this_repository() {
        // ADR-0013 item 7: tier-1 workspaces by prefix, artifacts by shape.
        assert_eq!(
            profile_for_deliverable_path("crates/orchestration/src/lib.rs"),
            Some("rust")
        );
        assert_eq!(
            profile_for_deliverable_path("site/src/index.ts"),
            Some("typescript")
        );
        assert_eq!(
            profile_for_deliverable_path("products/video-call-evaluation-v4/src/app/page.tsx"),
            Some("typescript")
        );
        assert_eq!(
            profile_for_deliverable_path("docs/reports/topic.md"),
            Some("markdown")
        );
        assert_eq!(
            profile_for_deliverable_path("config/verification-profiles.v1.toml"),
            Some("toml")
        );
        assert_eq!(
            profile_for_deliverable_path("contracts/stages/verify.v0.json"),
            Some("json")
        );
        assert_eq!(
            profile_for_deliverable_path("infra/compose/Dockerfile.gateway"),
            Some("dockerfile")
        );
        assert_eq!(
            profile_for_deliverable_path("scripts/check.sh"),
            Some("shell")
        );
        assert_eq!(profile_for_deliverable_path("vendor/service.cpp"), None);
        assert_eq!(profile_for_deliverable_path("LICENSE"), None);
    }

    #[test]
    fn deliverable_paths_reads_feature_ticket_heading_section() {
        let feature_ticket = "\
# MAMBO-4752-01-F1: Product scaffold and command registry

## Deliverable paths

- products/video-call-evaluation-v4/package.json
- `config/test-commands.v2.toml`
- ../escape.toml

## Seams
### Provides
- scaffold: workspace root
";
        assert_eq!(
            deliverable_paths(feature_ticket),
            vec![
                "products/video-call-evaluation-v4/package.json".to_owned(),
                "config/test-commands.v2.toml".to_owned(),
            ]
        );
    }

    #[test]
    fn rule_table_ids_are_unique_and_sorted() {
        let ids: Vec<&str> = RULES.iter().map(|rule| rule.id).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(ids, sorted);
    }

    // -- Seam-citation lint (MAMBO-3-57) ------------------------------

    /// A `Cited seams:` block appended after the Live seams section.
    const CITED: &str = "\n\
        Cited seams:\n\
        \n\
        - `crates/widgets/src/lib.rs:Widget`\n\
        - crates/widgets/src/lib.rs:widget_count\n\
        - `crates/widgets/README.md`\n";

    /// A base-commit resolver over a fixed two-file tree.
    fn fixture_base(path: &str) -> Result<Option<String>, String> {
        match path {
            "crates/widgets/src/lib.rs" => Ok(Some(
                "pub struct Widget {}\n\npub(crate) fn widget_count() -> usize { 0 }\n".to_owned(),
            )),
            "crates/widgets/README.md" => Ok(Some("widgets\n".to_owned())),
            _ => Ok(None),
        }
    }

    #[test]
    fn cited_seams_parses_entries_with_and_without_symbols() {
        let content = format!("{CONFORMING}{CITED}");
        let citations = cited_seams(&content);
        assert_eq!(citations.len(), 3, "{citations:?}");
        assert_eq!(citations[0].path, "crates/widgets/src/lib.rs");
        assert_eq!(citations[0].symbol.as_deref(), Some("Widget"));
        assert_eq!(citations[1].symbol.as_deref(), Some("widget_count"));
        assert_eq!(citations[2].path, "crates/widgets/README.md");
        assert_eq!(citations[2].symbol, None);
    }

    #[test]
    fn ticket_without_cited_seams_section_is_a_no_op_pass() {
        assert_eq!(cited_seams(CONFORMING), Vec::new());
        assert_eq!(
            check_cited_seams(CONFORMING, |_| panic!("resolver must not run")),
            Vec::new()
        );
    }

    #[test]
    fn all_cited_seams_existing_at_base_pass() {
        let content = format!("{CONFORMING}{CITED}");
        assert_eq!(check_cited_seams(&content, fixture_base), Vec::new());
    }

    #[test]
    fn missing_path_at_base_fails_naming_the_path() {
        let content =
            format!("{CONFORMING}\nCited seams:\n\n- `crates/widgets/src/gone.rs:Widget`\n");
        let violations = check_cited_seams(&content, fixture_base);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, SEAM_RULE_ID);
        assert!(
            violations[0]
                .message
                .contains("`crates/widgets/src/gone.rs` does not exist at the base commit"),
            "{}",
            violations[0].message
        );
    }

    #[test]
    fn file_exists_but_symbol_missing_fails_naming_the_symbol() {
        let content =
            format!("{CONFORMING}\nCited seams:\n\n- `crates/widgets/src/lib.rs:Gadget`\n");
        let violations = check_cited_seams(&content, fixture_base);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, SEAM_RULE_ID);
        assert!(
            violations[0].message.contains("`Gadget`")
                && violations[0]
                    .message
                    .contains("`crates/widgets/src/lib.rs`"),
            "{}",
            violations[0].message
        );
    }

    #[test]
    fn unreadable_base_fails_with_the_resolver_error() {
        let content = format!("{CONFORMING}{CITED}");
        let violations = check_cited_seams(&content, |_| {
            Err("cannot resolve base commit `oops`".to_owned())
        });
        assert_eq!(violations.len(), 3, "{violations:?}");
        assert!(
            violations[0]
                .message
                .contains("cannot resolve base commit `oops`")
        );
    }

    #[test]
    fn symbol_match_requires_a_definition_keyword_and_whole_word() {
        // A bare mention is not a definition.
        assert!(!symbol_defined("Widget is great", "Widget"));
        // A prefix of a longer identifier is not a match.
        assert!(!symbol_defined("pub struct WidgetFactory {}", "Widget"));
        // A keyword glued to another identifier is not a definition.
        assert!(!symbol_defined("my_fn Widget", "Widget"));
        // fn/struct/enum/trait/const all count.
        assert!(symbol_defined("pub async fn run(", "run"));
        assert!(symbol_defined(
            "struct DisposableStore {",
            "DisposableStore"
        ));
        assert!(symbol_defined("pub enum Verdict {", "Verdict"));
        assert!(symbol_defined("pub trait Store:", "Store"));
        assert!(symbol_defined("pub const LIMIT: usize = 1;", "LIMIT"));
    }

    #[test]
    fn cited_seams_section_ends_at_the_first_non_item_line() {
        let content = format!(
            "{CONFORMING}\nCited seams:\n\n- `a.rs:Alpha`\n\nProse resumes here.\n\n- `b.rs:Beta`\n"
        );
        let citations = cited_seams(&content);
        assert_eq!(citations.len(), 1, "{citations:?}");
        assert_eq!(citations[0].path, "a.rs");
    }

    // -- Guard-corpus lint (SALSA-3-30, gap ledger row #46) -----------------

    /// A ticket whose `Required change` section names a configured guard
    /// source path, with a caller-supplied Acceptance criteria section.
    fn with_guard_path_in_scope(acceptance_criteria: &str) -> String {
        CONFORMING
            .replacen(
                "Change `crates/contracts/src/lib.rs:1`.",
                &format!("Change `{}`.", GUARD_SOURCE_PATHS[0]),
                1,
            )
            .replacen("- [ ] One criterion.", acceptance_criteria, 1)
    }

    #[test]
    fn tkt020_refuses_guard_path_without_corpus_criterion() {
        for acceptance_criteria in [
            "- [ ] One criterion.",
            "- [ ] A corpus check happens somewhere.",
            "- [ ] A unit test `guard_scan_probe` runs here.",
        ] {
            let content = with_guard_path_in_scope(acceptance_criteria);
            let findings = lint_ticket(&content);
            assert_eq!(findings.len(), 1, "{acceptance_criteria:?} -> {findings:?}");
            assert_eq!(findings[0].rule, "TKT020");
            assert!(
                findings[0].message.contains("gap ledger row #46")
                    && findings[0].message.contains(GUARD_SOURCE_PATHS[0]),
                "{:?}",
                findings[0].message
            );
        }
    }

    #[test]
    fn tkt020_passes_guard_path_with_corpus_criterion() {
        let content = with_guard_path_in_scope(
            "- [ ] A unit test `guard_corpus_probe` walks the tracked corpus \
             (`git ls-files`) and asserts zero refusals.",
        );
        assert_eq!(lint_ticket(&content), Vec::new());
    }

    #[test]
    fn tkt020_non_guard_ticket_is_unaffected() {
        assert!(!rules_fired(CONFORMING).contains(&"TKT020"));
        // Mentioning "corpus" in prose with no configured guard path named
        // in scope never triggers the rule.
        let content = CONFORMING.replacen(
            "Change `crates/contracts/src/lib.rs:1`.",
            "Change `crates/contracts/src/lib.rs:1` and add a corpus fixture.",
            1,
        );
        assert!(!rules_fired(&content).contains(&"TKT020"));
    }

    /// SALSA-3-30 AC3: the real SALSA-3-27 ticket text passes the rule
    /// as-is (its `Required change` section names the guard path and its
    /// Acceptance criteria section names a corpus-walking unit test).
    #[test]
    fn tkt020_real_salsa_3_27_ticket_passes_as_is() {
        let content =
            include_str!("../../../docs/tickets/phase-3/SALSA-3-27-literal-aware-brace-guard.md");
        assert!(
            !rules_fired(content).contains(&"TKT020"),
            "SALSA-3-27's ticket text must satisfy the guard-corpus criterion as-is"
        );
    }
}
