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
//! content it obtained itself. Canonical epics additionally compile through
//! [`render_epic_authority`]: model prose stays explanatory while P0s,
//! invariants, acceptance mappings, and the complete epic authority are
//! rendered deterministically and checked byte-for-byte.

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

/// The exact (trimmed) marker line that opens a named-invariant block
/// (MAMBO-3-62): the PRD layer's opt-in convention for distilling a
/// behavioral requirement into one mechanically re-checkable claim.
pub const NAMED_INVARIANTS_MARKER: &str = "Named invariants:";

/// Stable rule id for named-invariant violations (MAMBO-3-62).
pub const NAMED_INVARIANTS_RULE_ID: &str = "PRD004";

/// Stable rule id for canonical epic identity and traceability violations.
pub const CANONICAL_TRACEABILITY_RULE_ID: &str = "PRD005";

pub const EPIC_AUTHORITY_BEGIN: &str = "<!-- MAMBO:EPIC-AUTHORITY:BEGIN -->";
pub const EPIC_AUTHORITY_END: &str = "<!-- MAMBO:EPIC-AUTHORITY:END -->";

const CANONICAL_TRACEABILITY_REMEDY: &str = "preserve every canonical epic P0 declaration \
     verbatim, preserve every canonical invariant as `INV-<NN>` with its verbatim claim, and \
     include exactly one `| AC-<NN> | ... | <verbatim criterion> |` primary matrix row for \
     every canonical acceptance criterion; do not rename, omit, duplicate, or invent ids";

const NAMED_INVARIANTS_REMEDY: &str = "list each invariant under the `Named invariants:` marker as \
     `- INV-<N>: <single-sentence behavioral claim> (from: <requirement ref>)`, \
     numbering them 1, 2, 3… without gaps or repeats, and citing a requirement \
     whose text appears elsewhere in the PRD";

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
    Rule {
        id: NAMED_INVARIANTS_RULE_ID,
        requirement: "A `Named invariants:` block, when present, MUST list at least \
                      one entry; every entry MUST be a list item of the form \
                      `INV-<N>: <single-sentence behavioral claim> (from: \
                      <requirement ref>)`, the ids MUST be unique and sequential \
                      from 1, and every `from:` reference MUST resolve to text \
                      present elsewhere in the PRD.",
        remedy: NAMED_INVARIANTS_REMEDY,
        check: check_named_invariant_block,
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

/// Lint a PRD against both the generic document contract and canonical ids
/// declared by its authoritative epic. Epics without canonical declarations
/// retain the generic behavior.
#[must_use]
pub fn lint_prd_with_epic(content: &str, declared_budget_usd: f64, epic: &str) -> Vec<Violation> {
    let mut violations = lint_prd(content, declared_budget_usd);
    let canonical_p0 = canonical_entries(epic, "P0-");
    let canonical_ac = canonical_entries(epic, "AC-");
    if !canonical_p0.is_empty() && !canonical_ac.is_empty() {
        let source = PrdSource::parse(content);
        let rows = primary_ac_rows(content);
        violations.retain(|violation| {
            if violation.rule != "PRD002" {
                return true;
            }
            let Some(line) = source.lines.get(violation.line.saturating_sub(1)) else {
                return true;
            };
            let Some((_, p0_id)) = referenced_ids(line.text, "P0-").into_iter().next() else {
                return true;
            };
            let is_canonical = canonical_p0.iter().any(|entry| entry.id == p0_id);
            let mapped = rows.iter().any(|(_, _, row)| {
                referenced_ids(row, "P0-")
                    .iter()
                    .any(|(_, id)| id == &p0_id)
            });
            !(is_canonical && mapped)
        });
    }
    violations.extend(check_canonical_traceability(content, epic));
    violations.sort_by(|a, b| (a.line, a.rule).cmp(&(b.line, b.rule)));
    violations
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CanonicalEntry {
    id: String,
    claim: String,
    declaration: String,
}

fn canonical_entries(content: &str, prefix: &str) -> Vec<CanonicalEntry> {
    content
        .lines()
        .filter_map(|line| {
            let declaration = line.trim();
            let payload = declaration.strip_prefix("- **")?;
            let (header, claim) = payload.split_once("**")?;
            let candidate = header
                .split_whitespace()
                .next()?
                .trim_end_matches([':', '—']);
            let digits = candidate.strip_prefix(prefix)?;
            if digits.len() != 2 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let claim = claim.trim();
            if claim.is_empty() {
                return None;
            }
            Some(CanonicalEntry {
                id: candidate.to_owned(),
                claim: claim.to_owned(),
                declaration: declaration.to_owned(),
            })
        })
        .collect()
}

fn referenced_ids(content: &str, prefix: &str) -> Vec<(usize, String)> {
    let source = PrdSource::parse(content);
    let mut ids = Vec::new();
    for line in source.scannable() {
        let mut rest = line.text;
        while let Some(at) = rest.find(prefix) {
            let candidate = &rest[at..];
            let digits = candidate[prefix.len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>();
            if digits.len() == 2 {
                ids.push((line.number, format!("{prefix}{digits}")));
            }
            rest = &candidate[prefix.len()..];
        }
    }
    ids
}

/// Deterministically renders every binding PRD section from the authoritative
/// epic. `None` preserves compatibility for epics without canonical ids.
pub fn render_epic_authority(epic: &str) -> Result<Option<String>, Vec<String>> {
    let p0 = canonical_entries(epic, "P0-");
    let invariants = canonical_entries(epic, "INV-");
    let acceptance = canonical_entries(epic, "AC-");
    if p0.is_empty() && invariants.is_empty() && acceptance.is_empty() {
        return Ok(None);
    }

    let mut errors = Vec::new();
    for (label, entries) in [
        ("P0", p0.as_slice()),
        ("invariant", invariants.as_slice()),
        ("acceptance criterion", acceptance.as_slice()),
    ] {
        if entries.is_empty() {
            errors.push(format!("canonical epic declares no {label} entries"));
        }
        for (index, entry) in entries.iter().enumerate() {
            if entries[..index].iter().any(|prior| prior.id == entry.id) {
                errors.push(format!(
                    "canonical epic declares {} more than once",
                    entry.id
                ));
            }
            if entry.claim.contains('|') {
                errors.push(format!(
                    "{} claim contains `|`, which cannot be rendered byte-exactly in the canonical table",
                    entry.id
                ));
            }
        }
    }
    if epic.contains(EPIC_AUTHORITY_BEGIN) || epic.contains(EPIC_AUTHORITY_END) {
        errors.push("epic contains a reserved MAMBO authority marker".to_owned());
    }

    let mut invariant_sources = Vec::new();
    for invariant in &invariants {
        let source = acceptance.iter().find_map(|criterion| {
            let invariant_ids = referenced_ids(&criterion.declaration, "INV-");
            if !invariant_ids.iter().any(|(_, id)| id == &invariant.id) {
                return None;
            }
            referenced_ids(&criterion.declaration, "P0-")
                .into_iter()
                .next()
                .map(|(_, id)| id)
        });
        match source {
            Some(source) if p0.iter().any(|entry| entry.id == source) => {
                invariant_sources.push(source)
            }
            _ => errors.push(format!(
                "{} has no canonical acceptance criterion mapping it to a P0 requirement",
                invariant.id
            )),
        }
    }

    for criterion in &acceptance {
        for (_, id) in referenced_ids(&criterion.declaration, "P0-") {
            if !p0.iter().any(|entry| entry.id == id) {
                errors.push(format!("{} cites unknown {id}", criterion.id));
            }
        }
        for (_, id) in referenced_ids(&criterion.declaration, "INV-") {
            if !invariants.iter().any(|entry| entry.id == id) {
                errors.push(format!("{} cites unknown {id}", criterion.id));
            }
        }
    }
    if !errors.is_empty() {
        errors.sort();
        errors.dedup();
        return Err(errors);
    }

    let mut rendered = String::from(
        "## Feature Requirements\n\n> This section is generated from the pinned epic. It is binding; model-authored narrative cannot add, remove, or reinterpret it.\n\n### P0 — Canonical product requirements\n\n",
    );
    for entry in &p0 {
        rendered.push_str(&entry.declaration);
        rendered.push('\n');
    }
    rendered.push_str("\nNamed invariants:\n");
    for (entry, source) in invariants.iter().zip(&invariant_sources) {
        rendered.push_str(&format!(
            "- {}: {} (from: {})\n",
            entry.id, entry.claim, source
        ));
    }
    rendered.push_str(
        "\n## Canonical Acceptance Traceability\n\n| Canonical AC ID | Canonical P0 IDs | Canonical invariant IDs | Canonical criterion |\n|---|---|---|---|\n",
    );
    for entry in &acceptance {
        let p0_ids = referenced_ids(&entry.declaration, "P0-")
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>()
            .join(", ");
        let invariant_ids = referenced_ids(&entry.declaration, "INV-")
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>()
            .join(", ");
        rendered.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            entry.id, p0_ids, invariant_ids, entry.claim
        ));
    }
    rendered.push_str(
        "\n## Binding Product Authority — Verbatim Epic\n\n> The pinned epic below is the complete product authority. In any conflict, it overrides explanatory PRD narrative.\n\n",
    );
    rendered.push_str(EPIC_AUTHORITY_BEGIN);
    rendered.push('\n');
    rendered.push_str(epic.trim_end());
    rendered.push('\n');
    rendered.push_str(EPIC_AUTHORITY_END);
    rendered.push('\n');
    Ok(Some(rendered))
}

fn primary_ac_rows(content: &str) -> Vec<(usize, String, String)> {
    PrdSource::parse(content)
        .scannable()
        .filter_map(|line| {
            let trimmed = line.text.trim();
            if !trimmed.starts_with('|') {
                return None;
            }
            let cells = trimmed
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>();
            let id = cells.first()?.to_string();
            let digits = id.strip_prefix("AC-")?;
            if digits.len() != 2 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            Some((line.number, id, cells.join(" | ")))
        })
        .collect()
}

fn invariant_declarations(content: &str) -> Vec<(usize, String, String)> {
    PrdSource::parse(content)
        .scannable()
        .filter_map(|line| {
            let payload = line.text.trim().strip_prefix("- INV-")?;
            let (digits, rest) = payload.split_once(':')?;
            if digits.len() != 2 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            Some((line.number, format!("INV-{digits}"), rest.trim().to_owned()))
        })
        .collect()
}

fn violation(line: usize, message: String) -> Violation {
    Violation {
        rule: CANONICAL_TRACEABILITY_RULE_ID,
        line,
        message,
        remedy: CANONICAL_TRACEABILITY_REMEDY,
    }
}

fn check_canonical_traceability(content: &str, epic: &str) -> Vec<Violation> {
    let canonical_p0 = canonical_entries(epic, "P0-");
    let canonical_invariants = canonical_entries(epic, "INV-");
    let canonical_ac = canonical_entries(epic, "AC-");
    if canonical_p0.is_empty() && canonical_invariants.is_empty() && canonical_ac.is_empty() {
        return Vec::new();
    }

    let mut findings = Vec::new();
    match render_epic_authority(epic) {
        Ok(Some(expected)) => {
            if content.matches(&expected).count() != 1 {
                findings.push(violation(
                    1,
                    "machine-generated binding authority is missing or differs from the pinned epic"
                        .to_owned(),
                ));
            }
        }
        Ok(None) => {}
        Err(errors) => {
            findings.extend(errors.into_iter().map(|error| {
                violation(1, format!("authoritative epic cannot be compiled: {error}"))
            }));
        }
    }

    let source = PrdSource::parse(content);
    let p0_lines = requirement_lines(&source);

    for entry in &canonical_p0 {
        let matches = p0_lines
            .iter()
            .filter(|line| line.text.trim() == entry.declaration)
            .count();
        if matches != 1 {
            findings.push(violation(
                1,
                format!(
                    "{} canonical P0 declaration occurs {matches} times; expected exactly once",
                    entry.id
                ),
            ));
        }
    }
    if !canonical_p0.is_empty() {
        for (line, id) in referenced_ids(content, "P0-") {
            if !canonical_p0.iter().any(|entry| entry.id == id) {
                findings.push(violation(
                    line,
                    format!("{id} is not declared by the authoritative epic"),
                ));
            }
        }
    }

    let declared_invariants = invariant_declarations(content);
    for entry in &canonical_invariants {
        let matching = declared_invariants
            .iter()
            .filter(|(_, id, body)| id == &entry.id && body.starts_with(&entry.claim))
            .collect::<Vec<_>>();
        if matching.len() != 1 {
            findings.push(violation(
                matching.first().map_or(1, |(line, _, _)| *line),
                format!(
                    "{} canonical invariant occurs {} times with its verbatim claim; expected exactly once",
                    entry.id,
                    matching.len()
                ),
            ));
        }
    }
    if !canonical_invariants.is_empty() {
        for (line, id) in referenced_ids(content, "INV-") {
            if !canonical_invariants.iter().any(|entry| entry.id == id) {
                findings.push(violation(
                    line,
                    format!("{id} is not declared by the authoritative epic"),
                ));
            }
        }
    }

    let rows = primary_ac_rows(content);
    for entry in &canonical_ac {
        let required_p0 = referenced_ids(&entry.declaration, "P0-")
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>();
        let required_invariants = referenced_ids(&entry.declaration, "INV-")
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>();
        let matching = rows
            .iter()
            .filter(|(_, id, row)| {
                let row_p0 = referenced_ids(row, "P0-");
                let row_invariants = referenced_ids(row, "INV-");
                id == &entry.id
                    && row.contains(&entry.claim)
                    && required_p0
                        .iter()
                        .all(|required| row_p0.iter().any(|(_, id)| id == required))
                    && required_invariants
                        .iter()
                        .all(|required| row_invariants.iter().any(|(_, id)| id == required))
            })
            .collect::<Vec<_>>();
        if matching.len() != 1 {
            findings.push(violation(
                matching.first().map_or(1, |(line, _, _)| *line),
                format!(
                    "{} primary traceability row occurs {} times with its verbatim criterion and canonical P0/invariant mappings; expected exactly once",
                    entry.id,
                    matching.len()
                ),
            ));
        }
    }
    if !canonical_ac.is_empty() {
        for (line, id) in referenced_ids(content, "AC-") {
            if !canonical_ac.iter().any(|entry| entry.id == id) {
                findings.push(violation(
                    line,
                    format!("{id} is not declared by the authoritative epic"),
                ));
            }
        }
        for line in source.scannable().filter(|line| {
            line.text.contains("[ ]") || line.text.contains("[x]") || line.text.contains("[X]")
        }) {
            let cited = referenced_ids(line.text, "AC-");
            if cited.is_empty() {
                findings.push(violation(
                    line.number,
                    "elaborated checkbox criterion cites no canonical AC-<NN> parent".to_owned(),
                ));
            }
        }
    }
    findings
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

fn is_requirement_list_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("- ") || trimmed.starts_with("* ")
}

fn starts_new_requirement(line: &str) -> bool {
    is_requirement_list_item(line)
        && ["P0", "P1", "P2"].iter().any(|priority| {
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
/// Feature Requirements section's scannable lines that open a P0
/// requirement block under exactly the walk `check_p0_binary_criteria`
/// uses, so the decomposition DAG's traceability keys and this lint
/// agree on what counts as a P0 requirement.
#[must_use]
pub fn p0_requirements(content: &str) -> Vec<String> {
    let source = PrdSource::parse(content);
    let lines = requirement_lines(&source);
    let mut requirements = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if is_requirement_list_item(line.text)
            && mentions_p0(line.text)
            && heading_level(line.text).is_none()
            && !is_section_marker_any(line.text)
        {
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

/// The scannable lines a requirement walk may see: the body of the
/// `Feature Requirements` section — PRD002's normative sentence and the
/// PM skill both scope P0 requirements to that section, so prose that
/// merely mentions "P0" elsewhere in the document is not a requirement —
/// minus any `Named invariants:` block (MAMBO-3-62). An invariant entry
/// quotes the requirement it is distilled from, so without that filter a
/// `(from: P0: …)` citation would masquerade as a second P0 requirement.
///
/// The section runs from its marker to the next marker of another
/// required section or, when the marker is a `#` heading, the next
/// heading at the same or a shallower level. A missing section yields no
/// requirement lines; PRD001 reports the absence.
fn requirement_lines<'s, 'a>(source: &'s PrdSource<'a>) -> Vec<&'s SourceLine<'a>> {
    let block_lines = block_line_numbers(&invariant_blocks(source));
    let scannable: Vec<&SourceLine<'_>> = source
        .scannable()
        .filter(|line| !block_lines.contains(&line.number))
        .collect();
    let Some(start) = scannable
        .iter()
        .position(|line| is_section_marker(line.text, FEATURE_REQUIREMENTS_SECTION))
    else {
        return Vec::new();
    };
    let section_level = heading_level(scannable[start].text);
    let body = &scannable[start + 1..];
    let end = body
        .iter()
        .position(|line| closes_feature_requirements(line.text, section_level))
        .unwrap_or(body.len());
    body[..end].to_vec()
}

/// The required section PRD002 scopes P0 requirements to.
const FEATURE_REQUIREMENTS_SECTION: &str = "Feature Requirements";

/// `## Heading` → `Some(2)`; non-heading lines (including bold section
/// markers) → `None`.
fn heading_level(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    ((1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ')).then_some(hashes)
}

/// Whether `line` ends the Feature Requirements section: another required
/// section starts, or (for a `#`-heading section) a heading at the same
/// or a shallower level begins.
fn closes_feature_requirements(line: &str, section_level: Option<usize>) -> bool {
    let other_section = REQUIRED_SECTIONS
        .iter()
        .filter(|section| **section != FEATURE_REQUIREMENTS_SECTION)
        .any(|section| is_section_marker(line, section));
    if other_section {
        return true;
    }
    match (section_level, heading_level(line)) {
        (Some(section), Some(level)) => level <= section,
        _ => false,
    }
}

fn check_p0_binary_criteria(source: &PrdSource, _: &LintContext) -> Vec<Finding> {
    let lines = requirement_lines(source);
    let mut findings = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if is_requirement_list_item(line.text)
            && mentions_p0(line.text)
            && heading_level(line.text).is_none()
            && !is_section_marker_any(line.text)
        {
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

// --- named invariants (MAMBO-3-62) ------------------------------------
//
// The convention is the PRD twin of the ticket layer's marker-opened
// declaration blocks (MAMBO-3-50 TKT014/TKT015): a non-fenced line whose
// trimmed text is exactly `Named invariants:` opens the block, the block
// is the `- ` list items that immediately follow, and the first line that
// is not a list item closes it. Resolution of a `from:` reference follows
// the MAMBO-3-57 seam-citation spirit exactly — existence and name match,
// never semantics. A PRD without the marker declares no invariants and
// the whole rule is a no-op pass: adoption is opt-in, ratcheted PRD by
// PRD, and the explicit skip is recorded by the validation surface.

/// One well-formed entry of a `Named invariants:` block: a named,
/// mechanically re-checkable behavioral claim distilled from one
/// requirement of the same PRD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedInvariant {
    /// 1-based line of the list item carrying the entry.
    pub line: usize,
    /// The invariant's id, e.g. `INV-1`.
    pub id: String,
    /// The single-sentence behavioral claim.
    pub claim: String,
    /// The cited requirement reference, verbatim from `(from: …)`.
    pub from: String,
}

/// One entry of a marker-opened block: the 1-based source line and the
/// payload after the `- ` list marker, trimmed.
struct BlockEntry<'a> {
    line: usize,
    payload: &'a str,
}

/// A `Named invariants:` block: the marker's 1-based line and its list
/// entries.
struct InvariantBlock<'a> {
    marker_line: usize,
    entries: Vec<BlockEntry<'a>>,
}

/// Every `Named invariants:` block in source order. Fenced lines never
/// open a block and never contribute entries.
fn invariant_blocks<'a>(source: &PrdSource<'a>) -> Vec<InvariantBlock<'a>> {
    let mut blocks = Vec::new();
    let mut index = 0;
    while index < source.lines.len() {
        let line = &source.lines[index];
        if line.fenced || line.text.trim() != NAMED_INVARIANTS_MARKER {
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
        blocks.push(InvariantBlock {
            marker_line: line.number,
            entries,
        });
        index = cursor;
    }
    blocks
}

/// One parsed entry payload: the declared number plus the claim and the
/// cited requirement reference.
struct ParsedEntry {
    number: u32,
    id: String,
    claim: String,
    from: String,
}

/// Parse `INV-<N>: <claim> (from: <requirement ref>)`. `None` is the
/// single malformed-entry verdict — the finding states the full shape
/// rather than guessing which half the author meant.
fn parse_invariant_entry(payload: &str) -> Option<ParsedEntry> {
    let rest = payload.strip_prefix("INV-")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let number: u32 = digits.parse().ok()?;
    if number == 0 {
        return None;
    }
    let body = rest[digits.len()..].strip_prefix(':')?.trim();
    let body = body.strip_suffix(')')?;
    let open = body.rfind("(from:")?;
    let from = body[open + "(from:".len()..].trim();
    let claim = body[..open].trim();
    if claim.is_empty() || from.is_empty() {
        return None;
    }
    Some(ParsedEntry {
        number,
        id: format!("INV-{digits}"),
        claim: claim.to_owned(),
        from: from.to_owned(),
    })
}

/// Does `text` start an invariant entry (`INV-<N>:`), with or without its
/// `- ` list marker? Used to catch entries written outside the list shape.
fn looks_like_invariant_entry(text: &str) -> bool {
    let trimmed = text.trim_start();
    let candidate = trimmed.strip_prefix("- ").unwrap_or(trimmed);
    let Some(rest) = candidate.strip_prefix("INV-") else {
        return false;
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && rest[digits..].starts_with(':')
}

/// Does `reference` resolve? The cited text must appear verbatim on some
/// scannable PRD line that is not itself part of a `Named invariants:`
/// block — existence and name match only, exactly as MAMBO-3-57 resolves
/// seam citations.
fn reference_resolves(source: &PrdSource, block_lines: &[usize], reference: &str) -> bool {
    source
        .scannable()
        .filter(|line| !block_lines.contains(&line.number))
        .any(|line| line.text.contains(reference))
}

/// The 1-based lines every `Named invariants:` block owns: its marker and
/// each of its entries. A `from:` reference never resolves against them.
fn block_line_numbers(blocks: &[InvariantBlock]) -> Vec<usize> {
    blocks
        .iter()
        .flat_map(|block| {
            std::iter::once(block.marker_line).chain(block.entries.iter().map(|entry| entry.line))
        })
        .collect()
}

fn check_named_invariant_block(source: &PrdSource, _: &LintContext) -> Vec<Finding> {
    let blocks = invariant_blocks(source);
    if blocks.is_empty() {
        // Absent section: the explicit, recorded skip. Nothing to check.
        return Vec::new();
    }
    let block_lines = block_line_numbers(&blocks);
    let mut findings = Vec::new();
    let mut expected = 1_u32;
    let mut seen: Vec<u32> = Vec::new();
    for block in &blocks {
        if block.entries.is_empty() {
            findings.push(Finding::new(
                block.marker_line,
                format!(
                    "`{NAMED_INVARIANTS_MARKER}` block declares no invariants; list one \
                     `- INV-<N>: <claim> (from: <requirement ref>)` per line or drop \
                     the block"
                ),
            ));
        }
        for entry in &block.entries {
            let Some(parsed) = parse_invariant_entry(entry.payload) else {
                findings.push(Finding::new(
                    entry.line,
                    format!(
                        "{:?} is not a named invariant of the form \
                         `INV-<N>: <single-sentence behavioral claim> \
                         (from: <requirement ref>)`",
                        entry.payload
                    ),
                ));
                continue;
            };
            if seen.contains(&parsed.number) {
                findings.push(Finding::new(
                    entry.line,
                    format!("{} is declared more than once", parsed.id),
                ));
                continue;
            }
            seen.push(parsed.number);
            if parsed.number != expected {
                findings.push(Finding::new(
                    entry.line,
                    format!(
                        "{} breaks the sequential numbering; expected INV-{expected}",
                        parsed.id
                    ),
                ));
            }
            expected = parsed.number + 1;
            if !reference_resolves(source, &block_lines, &parsed.from) {
                findings.push(Finding::new(
                    entry.line,
                    format!(
                        "{} cites requirement {:?}, which appears nowhere else in the PRD",
                        parsed.id, parsed.from
                    ),
                ));
            }
        }
    }
    for line in source.scannable() {
        if block_lines.contains(&line.number) || !looks_like_invariant_entry(line.text) {
            continue;
        }
        findings.push(Finding::new(
            line.number,
            format!(
                "named-invariant entry lies outside the `{NAMED_INVARIANTS_MARKER}` block's \
                 `- ` list"
            ),
        ));
    }
    findings
}

/// The well-formed entries of every `Named invariants:` block in a PRD —
/// the exact list every layer below the PRD consumes — or `None` when the
/// PRD declares no block at all (the recorded skip).
///
/// Malformed entries are [`NAMED_INVARIANTS_RULE_ID`] findings and are
/// never silently honored here: a block whose entries all fail the shape
/// yields an empty list, never a guess.
#[must_use]
pub fn named_invariants(content: &str) -> Option<Vec<NamedInvariant>> {
    let source = PrdSource::parse(content);
    let blocks = invariant_blocks(&source);
    if blocks.is_empty() {
        return None;
    }
    let block_lines = block_line_numbers(&blocks);
    let mut invariants = Vec::new();
    let mut seen: Vec<u32> = Vec::new();
    for entry in blocks.iter().flat_map(|block| block.entries.iter()) {
        let Some(parsed) = parse_invariant_entry(entry.payload) else {
            continue;
        };
        if seen.contains(&parsed.number) || !reference_resolves(&source, &block_lines, &parsed.from)
        {
            continue;
        }
        seen.push(parsed.number);
        invariants.push(NamedInvariant {
            line: entry.line,
            id: parsed.id,
            claim: parsed.claim,
            from: parsed.from,
        });
    }
    Some(invariants)
}

/// The one-line record of the convention's state for a PRD, for the
/// deterministic validation output: either the explicit skip (no block
/// declared — adoption is opt-in and the skip is never silent) or the
/// well-formed ids the PRD declares.
#[must_use]
pub fn named_invariants_record(content: &str) -> String {
    match named_invariants(content) {
        None => format!(
            "NAMED INVARIANTS: skipped — the PRD declares no `{NAMED_INVARIANTS_MARKER}` section."
        ),
        Some(invariants) if invariants.is_empty() => {
            "NAMED INVARIANTS: none well-formed.".to_owned()
        }
        Some(invariants) => format!(
            "NAMED INVARIANTS: {} declared ({}).",
            invariants.len(),
            invariants
                .iter()
                .map(|invariant| invariant.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Check only the named-invariant convention, without the rest of the PRD
/// contract: the fail-closed guard the Gate P reservation path runs before
/// it reserves anything. A PRD without the block passes with no findings.
#[must_use]
pub fn check_named_invariants(content: &str) -> Vec<Violation> {
    let source = PrdSource::parse(content);
    let context = LintContext {
        declared_budget_usd: 0.0,
    };
    let mut violations: Vec<Violation> = check_named_invariant_block(&source, &context)
        .into_iter()
        .map(|finding| Violation {
            rule: NAMED_INVARIANTS_RULE_ID,
            line: finding.line,
            message: finding.message,
            remedy: NAMED_INVARIANTS_REMEDY,
        })
        .collect();
    violations.sort_by_key(|violation| violation.line);
    violations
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

    fn canonical_epic() -> String {
        "# Epic\n\n\
         ## Critical product statements\n\n\
         - **P0-01 — Readiness first:** capture starts only after readiness.\n\n\
         ## Invariants\n\n\
         - **INV-01:** capture permission requires readiness.\n\n\
         ## Acceptance criteria and traceability\n\n\
         - **AC-01 [P0-01, INV-01]:** no capture occurs before readiness.\n"
            .to_owned()
    }

    fn canonical_prd() -> String {
        let base = conforming_prd();
        let narrative = base
            .split("## Feature Requirements")
            .next()
            .expect("narrative prefix");
        let authority = render_epic_authority(&canonical_epic())
            .expect("canonical epic compiles")
            .expect("canonical authority exists");
        format!(
            "{}\n\nBudget envelope: $40.00 USD\n\n{authority}",
            narrative.trim_end()
        )
    }

    #[test]
    fn conforming_prd_passes() {
        assert_eq!(lint_prd(&conforming_prd(), 40.0), Vec::new());
    }

    #[test]
    fn rehearsal_v4_epic_declares_the_expected_canonical_sets() {
        let epic = include_str!("../../../docs/epics/MAMBO-E-03-rehearsal-v4.md");
        assert_eq!(canonical_entries(epic, "P0-").len(), 12);
        assert_eq!(canonical_entries(epic, "INV-").len(), 12);
        assert_eq!(canonical_entries(epic, "AC-").len(), 34);
        let authority = render_epic_authority(epic)
            .expect("v4 epic compiles")
            .expect("v4 authority exists");
        assert!(authority.contains(epic.trim_end()));
        let prd = format!(
            "# PRD\nBudget envelope: $5.00 USD\n\n## Executive Summary\nSummary.\n\n## Problem Statement\nProblem.\n\n## User Personas\nPersona.\n\n## User Journeys\nJourney.\n\n{authority}"
        );
        assert_eq!(lint_prd_with_epic(&prd, 5.0, epic), Vec::new());
    }

    #[test]
    fn canonical_epic_identity_and_traceability_pass() {
        let prd = canonical_prd();
        assert_eq!(
            lint_prd_with_epic(&prd, 40.0, &canonical_epic()),
            Vec::new()
        );
        assert_eq!(
            named_invariants(&prd)
                .expect("canonical invariant block")
                .iter()
                .map(|invariant| invariant.id.as_str())
                .collect::<Vec<_>>(),
            ["INV-01"]
        );
    }

    #[test]
    fn canonical_ac_matrix_satisfies_the_binary_criterion_for_mapped_p0() {
        let prd = canonical_prd()
            .replace(
                "- [ ] [AC-01] Capture MUST remain blocked before readiness.\n",
                "",
            )
            .replace(
                "- [ ] [AC-01] A terminal request's chain renders without shell access.\n",
                "",
            );
        assert!(
            lint_prd(&prd, 40.0)
                .iter()
                .any(|violation| violation.rule == "PRD002")
        );
        assert_eq!(
            lint_prd_with_epic(&prd, 40.0, &canonical_epic()),
            Vec::new()
        );
    }

    #[test]
    fn canonical_traceability_rejects_a_row_without_epic_mappings() {
        let prd = canonical_prd().replace("| AC-01 | P0-01 | INV-01 |", "| AC-01 |  |  |");
        let violations = lint_prd_with_epic(&prd, 40.0, &canonical_epic());
        assert!(
            violations.iter().any(|violation| {
                violation.rule == CANONICAL_TRACEABILITY_RULE_ID
                    && violation
                        .message
                        .contains("AC-01 primary traceability row occurs 0 times")
            }),
            "{violations:?}"
        );
    }

    #[test]
    fn canonical_traceability_rejects_missing_duplicate_and_invented_ids() {
        let prd = canonical_prd().replace("| AC-01 |", "| AC-02 |").replace(
            "- INV-01: capture permission requires readiness. (from: P0-01)",
            "- INV-01: capture permission requires readiness. (from: P0-01)\n\
                 - INV-02: an invented claim. (from: P0-01)",
        );
        let violations = lint_prd_with_epic(&prd, 40.0, &canonical_epic());
        assert!(
            violations.iter().any(|violation| {
                violation.rule == CANONICAL_TRACEABILITY_RULE_ID
                    && violation
                        .message
                        .contains("AC-01 primary traceability row occurs 0 times")
            }),
            "{violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.message.contains("AC-02 is not declared")),
            "{violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.message.contains("INV-02 is not declared")),
            "{violations:?}"
        );
    }

    #[test]
    fn canonical_traceability_rejects_prd_that_renumbers_everything() {
        let violations = lint_prd_with_epic(&conforming_prd(), 40.0, &canonical_epic());
        for id in ["P0-01", "INV-01", "AC-01"] {
            assert!(
                violations
                    .iter()
                    .any(|violation| violation.rule == CANONICAL_TRACEABILITY_RULE_ID
                        && violation.message.contains(id)),
                "missing finding for {id}: {violations:?}"
            );
        }
    }

    #[test]
    fn p0_requirements_extracts_block_opening_lines_verbatim() {
        assert_eq!(
            p0_requirements(&conforming_prd()),
            vec!["- P0: Browse evidence chains.".to_owned()]
        );
    }

    #[test]
    fn feature_prose_that_mentions_p0_is_not_a_requirement() {
        let prd = conforming_prd().replace(
            "- P1: Spend charts.\n",
            "No additional guidance is authorized beyond the canonical P0 scope.\n\
             - P1: Spend charts.\n",
        );
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
        assert_eq!(
            p0_requirements(&prd),
            vec!["- P0: Browse evidence chains.".to_owned()]
        );
    }

    #[test]
    fn p0_priority_heading_is_not_a_requirement() {
        let prd = conforming_prd().replace(
            "## Feature Requirements\n",
            "## Feature Requirements\n### P0 — Canonical product requirements\n",
        );
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
        assert_eq!(
            p0_requirements(&prd),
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
    fn p0_prose_outside_feature_requirements_is_not_a_requirement() {
        let prd = conforming_prd().replace(
            "## Executive Summary\n",
            "## Release contract\n\
             The sole P0 realtime provider is fixed and must not change.\n\
             \n\
             ## Executive Summary\n",
        );
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
        assert_eq!(
            p0_requirements(&prd),
            vec!["- P0: Browse evidence chains.".to_owned()]
        );
    }

    #[test]
    fn heading_after_feature_requirements_closes_the_section() {
        let prd = format!(
            "{}\n## Appendix\nAppendix prose citing P0 without a criterion.\n",
            conforming_prd()
        );
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
        assert_eq!(
            p0_requirements(&prd),
            vec!["- P0: Browse evidence chains.".to_owned()]
        );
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

    // --- named invariants (MAMBO-3-62) --------------------------------

    /// The conforming PRD plus a well-formed `Named invariants:` block.
    /// Both `from:` references resolve to requirement text the PRD
    /// already carries.
    fn prd_with_invariants(entries: &str) -> String {
        format!("{}\nNamed invariants:\n{entries}", conforming_prd())
    }

    const WELL_FORMED: &str = "- INV-1: A terminal request's chain is never rendered \
                               with shell access. (from: P0: Browse evidence chains.)\n\
                               - INV-2: A spend chart never reports a cost the chain \
                               does not carry. (from: P1: Spend charts.)\n";

    #[test]
    fn well_formed_named_invariants_pass_and_parse() {
        let prd = prd_with_invariants(WELL_FORMED);
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
        assert_eq!(check_named_invariants(&prd), Vec::new());
        let invariants = named_invariants(&prd).expect("block declared");
        assert_eq!(
            invariants
                .iter()
                .map(|invariant| invariant.id.as_str())
                .collect::<Vec<_>>(),
            vec!["INV-1", "INV-2"]
        );
        assert_eq!(invariants[0].from, "P0: Browse evidence chains.");
        assert_eq!(
            invariants[1].claim,
            "A spend chart never reports a cost the chain does not carry."
        );
    }

    /// The line a finding must name: the 1-based line of `needle`.
    fn line_of(prd: &str, needle: &str) -> usize {
        prd.lines()
            .position(|line| line.contains(needle))
            .expect("fixture line present")
            + 1
    }

    #[test]
    fn duplicate_invariant_id_is_flagged_on_its_line() {
        let prd = prd_with_invariants(
            "- INV-1: A chain never renders with shell access. \
             (from: P0: Browse evidence chains.)\n\
             - INV-1: A spend chart never overstates cost. (from: P1: Spend charts.)\n",
        );
        let violations = check_named_invariants(&prd);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, "PRD004");
        assert_eq!(violations[0].line, line_of(&prd, "never overstates cost"));
        assert!(
            violations[0]
                .message
                .contains("INV-1 is declared more than once"),
            "{violations:?}"
        );
    }

    #[test]
    fn gapped_invariant_sequence_is_flagged_on_its_line() {
        let prd = prd_with_invariants(
            "- INV-1: A chain never renders with shell access. \
             (from: P0: Browse evidence chains.)\n\
             - INV-3: A spend chart never overstates cost. (from: P1: Spend charts.)\n",
        );
        let violations = check_named_invariants(&prd);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].line, line_of(&prd, "INV-3"));
        assert!(
            violations[0].message.contains("expected INV-2"),
            "{violations:?}"
        );
    }

    #[test]
    fn empty_claim_is_flagged_on_its_line() {
        let prd = prd_with_invariants("- INV-1:  (from: P0: Browse evidence chains.)\n");
        let violations = check_named_invariants(&prd);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].line, line_of(&prd, "INV-1:"));
        assert!(
            violations[0].message.contains("is not a named invariant"),
            "{violations:?}"
        );
        assert!(named_invariants(&prd).expect("block declared").is_empty());
    }

    #[test]
    fn unresolvable_from_reference_is_flagged_on_its_line() {
        let prd = prd_with_invariants(
            "- INV-1: A chain never renders with shell access. \
             (from: P0: Export evidence chains.)\n",
        );
        let violations = check_named_invariants(&prd);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].line, line_of(&prd, "INV-1"));
        assert!(
            violations[0]
                .message
                .contains("appears nowhere else in the PRD"),
            "{violations:?}"
        );
    }

    #[test]
    fn entry_outside_the_list_shape_is_flagged_on_its_line() {
        let prd = format!(
            "{}\nNamed invariants:\nINV-1: A chain never renders with shell access. \
             (from: P0: Browse evidence chains.)\n",
            conforming_prd()
        );
        let violations = check_named_invariants(&prd);
        assert_eq!(violations.len(), 2, "{violations:?}");
        assert_eq!(violations[0].line, line_of(&prd, "Named invariants:"));
        assert!(
            violations[0].message.contains("declares no invariants"),
            "{violations:?}"
        );
        assert_eq!(violations[1].line, line_of(&prd, "INV-1:"));
        assert!(violations[1].message.contains("outside"), "{violations:?}");
    }

    #[test]
    fn a_prd_without_the_block_declares_no_invariants_and_is_never_flagged() {
        let prd = conforming_prd();
        assert_eq!(check_named_invariants(&prd), Vec::new());
        assert_eq!(lint_prd(&prd, 40.0), Vec::new());
        assert_eq!(named_invariants(&prd), None);
    }

    #[test]
    fn fenced_named_invariants_never_open_a_block() {
        let prd = format!(
            "{}\n```\nNamed invariants:\n- INV-7: fenced, not a declaration. (from: nothing)\n```\n",
            conforming_prd()
        );
        assert_eq!(check_named_invariants(&prd), Vec::new());
        assert_eq!(named_invariants(&prd), None);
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
