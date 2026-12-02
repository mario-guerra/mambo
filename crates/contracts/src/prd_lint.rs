//! Deterministic, offline lint for PRD documents (SALSA-3-34).
//!
//! The normative authority is the PM skill `.agent/workflows/pm.md` plus
//! the SALSA-3-34 program-layer ticket: every rule in [`RULES`] enforces
//! exactly one structural requirement of the PRD contract — the five
//! required sections, binary acceptance criteria on every P0 requirement,
//! and the echoed program budget envelope. The lint is pure
//! text-in/diagnostics-out — no IO, no network, no database, no
//! environment reads, no subprocess, no model — so the program workflow's
//! deterministic `prd-lint` stage calls [`lint_prd`] in-process on PRD
//! content it obtained itself.

/// One violation of the PRD contract.
#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    /// Stable rule id, e.g. `"PRD001"`.
    pub rule: &'static str,
    /// 1-based line; 1 for whole-file findings.
    pub line: usize,
    /// What is wrong, specific to this finding.
    pub message: String,
    /// What to change, in the PM skill's own terminology.
    pub remedy: &'static str,
}

/// A location-bearing finding produced by one rule's check function;
/// [`lint_prd`] attaches the owning rule's id and remedy.
struct Finding {
    line: usize,
    message: String,
}

impl Finding {
    fn new(line: usize, message: String) -> Self {
        Self { line, message }
    }

    /// A whole-file finding anchored at line 1.
    fn whole_file(message: String) -> Self {
        Self::new(1, message)
    }
}

/// Lint input beyond the document text: the declared program budget the
/// PRD must echo.
pub struct LintContext {
    pub declared_budget_usd: f64,
}

/// One mechanically checked, normative PRD rule.
pub struct Rule {
    /// Stable rule id (`PRD001`…); never renumbered.
    pub id: &'static str,
    /// The normative requirement this rule enforces.
    pub requirement: &'static str,
    /// The remedy attached to every violation of this rule.
    pub remedy: &'static str,
    check: fn(&PrdSource, &LintContext) -> Vec<Finding>,
}

/// Required PRD sections per `.agent/workflows/pm.md`.
pub const REQUIRED_SECTIONS: [&str; 5] = [
    "Executive Summary",
    "Problem Statement",
    "User Personas",
    "User Journeys",
    "Feature Requirements",
];

/// The complete rule table. Table-driven by design: adding a rule means
/// adding one entry here plus its normative sentence in the PM skill.
pub static RULES: &[Rule] = &[
    Rule {
        id: "PRD001",
        requirement: "The PRD MUST contain each required section — Executive \
                      Summary, Problem Statement, User Personas, User Journeys, \
                      Feature Requirements — as a heading or bold section marker.",
        remedy: "add the missing section with a `## <section>` heading or a \
                 `**<section>:**` marker",
        check: check_required_sections,
    },
    Rule {
        id: "PRD002",
        requirement: "Every P0 requirement in Feature Requirements MUST carry at \
                      least one binary acceptance criterion (a checkbox `[ ]`/`[x]` \
                      or a MUST statement) before the next requirement begins.",
        remedy: "add a binary criterion to the P0 requirement, e.g. \
                 `- [ ] <verifiable condition>` or a MUST statement",
        check: check_p0_binary_criteria,
    },
    Rule {
        id: "PRD003",
        requirement: "The PRD MUST echo the program budget envelope on a line of \
                      the form `Budget envelope: $<amount> USD`, with the amount \
                      equal to the program request's cost_usd budget.",
        remedy: "add the exact line `Budget envelope: $<amount> USD` matching the \
                 program request's declared cost_usd budget",
        check: check_budget_echo,
    },
];

/// Lint one PRD's full text against [`RULES`].
///
/// Never fails and never panics: malformed input produces violations,
/// not errors. The returned violations are sorted by `(line, rule id)`,
/// so output is deterministic for identical input regardless of
/// environment.
#[must_use]
pub fn lint_prd(content: &str, declared_budget_usd: f64) -> Vec<Violation> {
    let source = PrdSource::parse(content);
    let context = LintContext {
        declared_budget_usd,
    };
    let mut violations: Vec<Violation> = Vec::new();
    for rule in RULES {
        for finding in (rule.check)(&source, &context) {
            violations.push(Violation {
                rule: rule.id,
                line: finding.line,
                message: finding.message,
                remedy: rule.remedy,
            });
        }
    }
    violations.sort_by(|a, b| (a.line, a.rule).cmp(&(b.line, b.rule)));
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

/// Structural extraction of a PRD. Extraction never fails; each rule
/// inspects the parts it needs, so one structural defect cannot
/// suppress evaluation of independent rules.
struct PrdSource<'a> {
    lines: Vec<SourceLine<'a>>,
}

impl<'a> PrdSource<'a> {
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
        Self { lines }
    }

    fn scannable(&self) -> impl Iterator<Item = &SourceLine<'a>> {
        self.lines.iter().filter(|line| !line.fenced)
    }

    /// The 1-based line of the first marker for `section`, if any.
    fn section_line(&self, section: &str) -> Option<usize> {
        self.scannable()
            .find(|line| is_section_marker(line.text, section))
            .map(|line| line.number)
    }
}

/// A line marks a section when it is a markdown heading (`#`…`######`)
/// or a bold marker (optionally inside a list item) whose text begins
/// with the section name after optional `N.`/`N)` numbering.
fn is_section_marker(line: &str, section: &str) -> bool {
    let trimmed = line.trim_start();
    let body = if let Some(after_hashes) = strip_heading(trimmed) {
        after_hashes
    } else if let Some(after_bold) = strip_bold_marker(trimmed) {
        after_bold
    } else {
        return false;
    };
    let body = strip_numbering(body).trim_start_matches(['*', ' ']);
    if let Some(rest) = body.strip_prefix(section) {
        rest.chars().next().is_none_or(|c| !c.is_alphanumeric())
    } else {
        false
    }
}

/// `## Heading` → `Heading` (1–6 hashes followed by a space).
fn strip_heading(line: &str) -> Option<&str> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&hashes) {
        line[hashes..].strip_prefix(' ').map(str::trim_start)
    } else {
        None
    }
}

/// `- **Name:**` / `1. **Name:**` / `**Name:**` → `Name:**`.
fn strip_bold_marker(line: &str) -> Option<&str> {
    let after_list = strip_numbering(line.strip_prefix(['-', '*']).unwrap_or(line));
    after_list.trim_start().strip_prefix("**")
}

/// `1. Rest` / `1) Rest` → `Rest`.
fn strip_numbering(text: &str) -> &str {
    let trimmed = text.trim_start();
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0
        && let Some(rest) = trimmed[digits..].strip_prefix(['.', ')'])
    {
        return rest.trim_start();
    }
    trimmed
}

fn check_required_sections(source: &PrdSource, _: &LintContext) -> Vec<Finding> {
    REQUIRED_SECTIONS
        .iter()
        .filter(|section| source.section_line(section).is_none())
        .map(|section| Finding::whole_file(format!("required section '{section}' is missing")))
        .collect()
}

/// Does this line contain `P0` as a standalone token?
fn mentions_p0(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(found) = line[start..].find("P0") {
        let at = start + found;
        let before_ok = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
        let after = at + 2;
        let after_ok = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = after;
    }
    false
}

fn starts_new_requirement(line: &str) -> bool {
    ["P0", "P1", "P2"].iter().any(|priority| {
        let mut search = 0;
        while let Some(found) = line[search..].find(priority) {
            let at = search + found;
            let bytes = line.as_bytes();
            let before_ok = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
            let after = at + priority.len();
            let after_ok = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
            if before_ok && after_ok {
                return true;
            }
            search = after;
        }
        false
    })
}

fn is_binary_criterion(line: &str) -> bool {
    line.contains("[ ]") || line.contains("[x]") || line.contains("[X]") || line.contains("MUST")
}

/// Extracts the PRD's P0 requirement lines, verbatim (SALSA-3-35): the
/// scannable lines that open a P0 requirement block under exactly the
/// walk `check_p0_binary_criteria` uses, so the decomposition DAG's
/// traceability keys and this lint agree on what counts as a P0
/// requirement.
#[must_use]
pub fn p0_requirements(content: &str) -> Vec<String> {
    let source = PrdSource::parse(content);
    let lines: Vec<&SourceLine> = source.scannable().collect();
    let mut requirements = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if mentions_p0(line.text) && !is_section_marker_any(line.text) {
            requirements.push(line.text.to_owned());
            let mut cursor = index + 1;
            while cursor < lines.len()
                && !starts_new_requirement(lines[cursor].text)
                && !is_section_marker_any(lines[cursor].text)
            {
                cursor += 1;
            }
            index = cursor;
        } else {
            index += 1;
        }
    }
    requirements
}

fn check_p0_binary_criteria(source: &PrdSource, _: &LintContext) -> Vec<Finding> {
    let lines: Vec<&SourceLine> = source.scannable().collect();
    let mut findings = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if mentions_p0(line.text) && !is_section_marker_any(line.text) {
            // The requirement's block: its own line plus following lines
            // until the next requirement or section marker.
            let mut satisfied = is_binary_criterion(line.text);
            let mut cursor = index + 1;
            while cursor < lines.len()
                && !starts_new_requirement(lines[cursor].text)
                && !is_section_marker_any(lines[cursor].text)
            {
                if is_binary_criterion(lines[cursor].text) {
                    satisfied = true;
                }
                cursor += 1;
            }
            if !satisfied {
                findings.push(Finding::new(
                    line.number,
                    "P0 requirement has no binary acceptance criterion".to_owned(),
                ));
            }
            index = cursor;
        } else {
            index += 1;
        }
    }
    findings
}

fn is_section_marker_any(line: &str) -> bool {
    REQUIRED_SECTIONS
        .iter()
        .any(|section| is_section_marker(line, section))
}

const BUDGET_MARKER: &str = "Budget envelope:";

fn check_budget_echo(source: &PrdSource, context: &LintContext) -> Vec<Finding> {
    for line in source.scannable() {
        let Some(offset) = line.text.find(BUDGET_MARKER) else {
            continue;
        };
        let rest = &line.text[offset + BUDGET_MARKER.len()..];
        let Some(amount) = parse_dollar_amount(rest) else {
            return vec![Finding::new(
                line.number,
                "budget envelope line carries no parseable $<amount>".to_owned(),
            )];
        };
        if (amount - context.declared_budget_usd).abs() > 0.005 {
            return vec![Finding::new(
                line.number,
                format!(
                    "budget envelope echoes ${amount:.2} but the program request \
                     declares ${:.2}",
                    context.declared_budget_usd
                ),
            )];
        }
        return Vec::new();
    }
    vec![Finding::whole_file(format!(
        "no budget envelope line found; expected `Budget envelope: ${:.2} USD`",
        context.declared_budget_usd
    ))]
}

/// Parses the first `$<number>` after the marker, e.g. ` $40.00 USD`.
fn parse_dollar_amount(text: &str) -> Option<f64> {
    let after_dollar = &text[text.find('$')? + 1..];
    let digits = after_dollar
        .chars()
        .take_while(|&c| c.is_ascii_digit() || c == '.')
        .collect::<String>();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conforming_prd() -> String {
        "# PRD: Self-serve evidence explorer\n\
         \n\
         ## Executive Summary\n\
         A read-only explorer for evidence chains.\n\
         \n\
         ## Problem Statement\n\
         Operators hand-decode envelopes today.\n\
         \n\
         ## User Personas\n\
         - Operator: audits runs daily.\n\
         \n\
         ## User Journeys\n\
         1. Operator opens a request and reads its outcome.\n\
         \n\
         ## Feature Requirements\n\
         - P0: Browse evidence chains.\n\
         - [ ] A terminal request's chain renders without shell access.\n\
         - P1: Spend charts.\n\
         \n\
         Budget envelope: $40.00 USD\n"
            .to_owned()
    }

    #[test]
    fn conforming_prd_passes() {
        assert_eq!(lint_prd(&conforming_prd(), 40.0), Vec::new());
    }

    #[test]
    fn p0_requirements_extracts_block_opening_lines_verbatim() {
        assert_eq!(
            p0_requirements(&conforming_prd()),
            vec!["- P0: Browse evidence chains.".to_owned()]
        );
    }

    #[test]
    fn p0_requirements_skips_fenced_lines_and_continuation_lines() {
        let prd = format!(
            "{}\n```\n- P0: fenced, not a requirement.\n```\n\
             - P0: Export evidence chains.\n\
             - [ ] Continuation lines MUST NOT count as separate requirements.\n",
            conforming_prd()
        );
        assert_eq!(
            p0_requirements(&prd),
            vec![
                "- P0: Browse evidence chains.".to_owned(),
                "- P0: Export evidence chains.".to_owned()
            ]
        );
    }

    #[test]
    fn missing_required_section_is_flagged() {
        let prd = conforming_prd().replace("## User Journeys", "## Journeys");
        let violations = lint_prd(&prd, 40.0);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, "PRD001");
        assert!(violations[0].message.contains("User Journeys"));
    }

    #[test]
    fn bold_marker_sections_are_recognized() {
        let prd = conforming_prd().replace(
            "## Executive Summary",
            "1. **Executive Summary:** the summary.",
        );
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
    }

    #[test]
    fn p0_without_binary_criterion_is_flagged() {
        let prd = conforming_prd().replace(
            "- [ ] A terminal request's chain renders without shell access.\n",
            "",
        );
        let violations = lint_prd(&prd, 40.0);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, "PRD002");
    }

    #[test]
    fn p0_with_must_statement_passes() {
        let prd = conforming_prd().replace(
            "- [ ] A terminal request's chain renders without shell access.",
            "  The explorer MUST render a terminal request's chain read-only.",
        );
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
    }

    #[test]
    fn missing_budget_echo_is_flagged() {
        let prd = conforming_prd().replace("Budget envelope: $40.00 USD\n", "");
        let violations = lint_prd(&prd, 40.0);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, "PRD003");
        assert!(violations[0].message.contains("$40.00"));
    }

    #[test]
    fn mismatched_budget_echo_is_flagged() {
        let violations = lint_prd(&conforming_prd(), 25.0);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, "PRD003");
        assert!(violations[0].message.contains("declares $25.00"));
    }

    #[test]
    fn fenced_content_is_ignored() {
        let prd = format!(
            "{}\n```\n## Fake Section\nP0: fake requirement without criteria\n```\n",
            conforming_prd()
        );
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
    }
}
