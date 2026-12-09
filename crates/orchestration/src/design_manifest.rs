//! MAMBO-3-63 — the architecture run's formal-risk manifest and the
//! deterministic rules the design-verify step decides on.
//!
//! The architecture stage declares, per component, whether the component's
//! design must be formally checked (`formal: required`) or is exempt by
//! rule (`formal: none`, with a one-line justification). The declaration
//! rides the architecture artifact the critique stage already reviews, as
//! one fenced block whose info string is the kind id — the kind travels in
//! the bytes (the MAMBO-3-55/3-58 planning-artifact convention), so one
//! kind's block can never be honored as another's.
//!
//! Everything here is pure, fail-closed computation over text: a manifest
//! that cannot be read is never partially honored, and no finding is ever
//! inferred from an absent declaration. No model runs on this path and no
//! checker is invoked from this module — `crate::design_verify` owns the
//! checker seam.

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Kind id of the architecture stage's formal-risk manifest. It is both
/// the fenced block's info string and the `schema_version` inside it.
pub const MANIFEST_KIND: &str = "design-manifest.v1";

/// Kind id of the design-verify report the step records on the chain.
pub const REPORT_KIND: &str = "design-verify-report.v1";

/// The architecture artifact carries no `design-manifest.v1` block.
pub const RULE_NO_MANIFEST: &str = "DV001";
/// The architecture artifact carries more than one block, or an
/// unterminated one.
pub const RULE_AMBIGUOUS_MANIFEST: &str = "DV002";
/// The block is not a well-formed manifest.
pub const RULE_MALFORMED_MANIFEST: &str = "DV003";
/// A component declares no recognized formal-risk value.
pub const RULE_UNDECLARED_COMPONENT: &str = "DV004";
/// A `formal: none` component carries no one-line justification (or claims
/// invariants it then never verifies).
pub const RULE_UNJUSTIFIED_SKIP: &str = "DV005";
/// A `formal: required` component ships no spec artifacts, or names no
/// invariant for them to verify.
pub const RULE_MISSING_SPEC: &str = "DV006";
/// A component names an `INV-` id the requirements document does not
/// declare.
pub const RULE_UNKNOWN_INVARIANT: &str = "DV007";
/// A component's behavioral `INV-` id is named by no checked property of
/// its spec.
pub const RULE_UNCOVERED_INVARIANT: &str = "DV008";
/// The pinned checker reported a property violation.
pub const RULE_PROPERTY_VIOLATED: &str = "DV009";
/// The pinned checker could not run to a verdict.
pub const RULE_CHECKER_UNAVAILABLE: &str = "DV010";

/// The provenance comment a spec property carries to name the `INV-` ids
/// it verifies (the MAMBO-3-61 provenance convention, in TLA+ comments):
/// `\* verifies INV-1, INV-2` directly above the property's definition.
pub const VERIFIES_MARKER: &str = "verifies";

/// A component's declared formal-risk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormalRisk {
    /// Stateful protocol, concurrency, multi-writer data, money/evidence
    /// integrity: the component must ship a checkable design spec.
    Required,
    /// Exempt by declared rule, with a justification.
    None,
    /// No recognized declaration — never inferred, always a finding.
    Undeclared,
}

impl FormalRisk {
    /// The stable machine spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::None => "none",
            Self::Undeclared => "undeclared",
        }
    }
}

/// One component's design spec: a TLA+ module and the TLC config naming
/// the properties to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentSpec {
    /// The TLA+ module name; the spec file is written as `<module>.tla`.
    pub module: String,
    /// The verbatim TLA+ source.
    pub tla: String,
    /// The verbatim TLC configuration.
    pub cfg: String,
}

/// One declared component of the architecture manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    pub name: String,
    pub formal: FormalRisk,
    /// The one-line justification a `formal: none` component must carry.
    pub justification: Option<String>,
    /// The `INV-` ids this component's design is behaviorally responsible
    /// for, as the architecture stage declares them.
    pub invariants: Vec<String>,
    pub spec: Option<ComponentSpec>,
}

/// The architecture stage's per-component formal-risk declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignManifest {
    pub components: Vec<Component>,
}

impl DesignManifest {
    /// `true` when no component triggers the formal layer: the step runs
    /// no checker and records the justified skip instead.
    #[must_use]
    pub fn is_all_skipped(&self) -> bool {
        self.components
            .iter()
            .all(|component| component.formal == FormalRisk::None)
    }
}

/// Lifts the one `design-manifest.v1` fenced block out of the architecture
/// artifact. Zero blocks, more than one, or an unterminated one all refuse
/// the whole artifact: a declaration the step cannot read is never a
/// declaration it honors.
pub fn extract_manifest(markdown: &str) -> Result<String, String> {
    let open_fence = format!("```{MANIFEST_KIND}");
    let mut blocks: Vec<String> = Vec::new();
    let mut body: Option<Vec<&str>> = None;
    for line in markdown.lines() {
        match body.as_mut() {
            Some(lines) => {
                if line.trim() == "```" {
                    blocks.push(lines.join("\n"));
                    body = None;
                } else {
                    lines.push(line);
                }
            }
            None => {
                if line.trim() == open_fence {
                    body = Some(Vec::new());
                }
            }
        }
    }
    if body.is_some() {
        return Err(format!(
            "{RULE_AMBIGUOUS_MANIFEST}: the architecture spec opens a `{MANIFEST_KIND}` block \
             that is never closed"
        ));
    }
    match blocks.len() {
        0 => Err(format!(
            "{RULE_NO_MANIFEST}: the architecture spec declares no `{MANIFEST_KIND}` block, so \
             no component's formal-risk is declared. Remedy: emit one fenced \
             ```{MANIFEST_KIND} block declaring `formal: required` or `formal: none` (with a \
             one-line justification) for every component."
        )),
        1 => Ok(blocks.remove(0)),
        count => Err(format!(
            "{RULE_AMBIGUOUS_MANIFEST}: the architecture spec declares {count} `{MANIFEST_KIND}` \
             blocks; exactly one is the manifest"
        )),
    }
}

fn require_object<'a>(
    value: &'a Value,
    what: &str,
) -> Result<&'a serde_json::Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{RULE_MALFORMED_MANIFEST}: {what} must be a JSON object"))
}

fn reject_unknown_keys(
    object: &serde_json::Map<String, Value>,
    allowed: &[&str],
    what: &str,
) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!(
                "{RULE_MALFORMED_MANIFEST}: {what} has unsupported key {key:?}"
            ));
        }
    }
    Ok(())
}

fn non_empty_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<String, String> {
    match object.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value.to_owned()),
        _ => Err(format!(
            "{RULE_MALFORMED_MANIFEST}: {what} requires a non-empty {key} string"
        )),
    }
}

/// Parses the manifest body fail-closed. An unrecognized `formal` value is
/// *not* a parse error: it becomes [`FormalRisk::Undeclared`] so the
/// finding can name the component that failed to declare.
pub fn parse_manifest(body: &str) -> Result<DesignManifest, String> {
    let value: Value = serde_json::from_str(body).map_err(|error| {
        format!("{RULE_MALFORMED_MANIFEST}: {MANIFEST_KIND} is not valid JSON: {error}")
    })?;
    let object = require_object(&value, MANIFEST_KIND)?;
    reject_unknown_keys(object, &["schema_version", "components"], MANIFEST_KIND)?;
    match object.get("schema_version").and_then(Value::as_str) {
        Some(found) if found == MANIFEST_KIND => {}
        Some(other) => {
            return Err(format!(
                "{RULE_MALFORMED_MANIFEST}: the block declares schema_version {other:?}"
            ));
        }
        None => {
            return Err(format!(
                "{RULE_MALFORMED_MANIFEST}: {MANIFEST_KIND} requires schema_version"
            ));
        }
    }
    let entries = object
        .get("components")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!("{RULE_MALFORMED_MANIFEST}: {MANIFEST_KIND} requires a components array")
        })?;
    if entries.is_empty() {
        return Err(format!(
            "{RULE_MALFORMED_MANIFEST}: {MANIFEST_KIND} declares no component"
        ));
    }
    let mut components = Vec::with_capacity(entries.len());
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in entries {
        let fields = require_object(entry, "a component entry")?;
        reject_unknown_keys(
            fields,
            &["name", "formal", "justification", "invariants", "spec"],
            "a component entry",
        )?;
        let name = non_empty_string(fields, "name", "a component entry")?;
        if !seen.insert(name.clone()) {
            return Err(format!(
                "{RULE_MALFORMED_MANIFEST}: component {name:?} is declared twice"
            ));
        }
        let formal = match fields.get("formal").and_then(Value::as_str) {
            Some("required") => FormalRisk::Required,
            Some("none") => FormalRisk::None,
            _ => FormalRisk::Undeclared,
        };
        let justification = fields
            .get("justification")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let invariants = match fields.get("invariants") {
            None => Vec::new(),
            Some(Value::Array(ids)) => {
                let mut parsed = Vec::with_capacity(ids.len());
                for id in ids {
                    let id = id.as_str().filter(|value| !value.trim().is_empty()).ok_or_else(|| {
                        format!(
                            "{RULE_MALFORMED_MANIFEST}: component {name:?} lists a non-string invariant id"
                        )
                    })?;
                    parsed.push(id.trim().to_owned());
                }
                parsed
            }
            Some(_) => {
                return Err(format!(
                    "{RULE_MALFORMED_MANIFEST}: component {name:?} must list invariants as an array"
                ));
            }
        };
        let spec = match fields.get("spec") {
            None | Some(Value::Null) => None,
            Some(spec) => {
                let fields = require_object(spec, &format!("component {name:?}'s spec"))?;
                let what = format!("component {name:?}'s spec");
                reject_unknown_keys(fields, &["module", "tla", "cfg"], &what)?;
                Some(ComponentSpec {
                    module: non_empty_string(fields, "module", &what)?,
                    tla: non_empty_string(fields, "tla", &what)?,
                    cfg: non_empty_string(fields, "cfg", &what)?,
                })
            }
        };
        components.push(Component {
            name,
            formal,
            justification,
            invariants,
            spec,
        });
    }
    Ok(DesignManifest { components })
}

/// The property names a TLC config actually checks: every name listed
/// under an `INVARIANT(S)` or `PROPERTY(IES)` keyword. A property the
/// config does not check covers nothing, however the spec annotates it.
#[must_use]
pub fn checked_properties(cfg: &str) -> BTreeSet<String> {
    const KEYWORDS: [&str; 14] = [
        "SPECIFICATION",
        "INIT",
        "NEXT",
        "CONSTANT",
        "CONSTANTS",
        "INVARIANT",
        "INVARIANTS",
        "PROPERTY",
        "PROPERTIES",
        "SYMMETRY",
        "CONSTRAINT",
        "ACTION_CONSTRAINT",
        "VIEW",
        "ALIAS",
    ];
    const CHECKING: [&str; 4] = ["INVARIANT", "INVARIANTS", "PROPERTY", "PROPERTIES"];
    let mut names = BTreeSet::new();
    let mut collecting = false;
    for line in cfg.lines() {
        let line = match line.split_once("\\*") {
            Some((before, _)) => before,
            None => line,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            collecting = false;
            continue;
        }
        let head = trimmed.split_whitespace().next().unwrap_or_default();
        if KEYWORDS.contains(&head) {
            collecting = CHECKING.contains(&head);
            if collecting {
                names.extend(
                    trimmed
                        .split_whitespace()
                        .skip(1)
                        .map(str::to_owned)
                        .filter(|name| !name.is_empty()),
                );
            }
            continue;
        }
        if collecting {
            names.extend(trimmed.split_whitespace().map(str::to_owned));
        }
    }
    names
}

/// Every `INV-` id a line names, in source order.
fn invariant_ids_on(line: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for token in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if let Some(ordinal) = token.strip_prefix("INV-")
            && !ordinal.is_empty()
            && ordinal.chars().all(|c| c.is_ascii_digit())
        {
            ids.push(token.to_owned());
        }
    }
    ids
}

/// The `INV-` ids each definition of a TLA+ module claims to verify: the
/// ids named by the `\* verifies INV-…` comment lines directly above the
/// definition. A blank line between the comment and the definition breaks
/// the attachment — provenance is never inferred across a gap.
#[must_use]
pub fn property_invariants(tla: &str) -> BTreeMap<String, Vec<String>> {
    let mut claims: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut pending: Vec<String> = Vec::new();
    for line in tla.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            pending.clear();
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix("\\*") {
            if comment.contains(VERIFIES_MARKER) {
                pending.extend(invariant_ids_on(comment));
            }
            continue;
        }
        if let Some((name, _)) = trimmed.split_once("==") {
            let name = name.trim();
            let is_definition = !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && name.starts_with(|c: char| c.is_ascii_alphabetic());
            if is_definition && !pending.is_empty() {
                claims
                    .entry(name.to_owned())
                    .or_default()
                    .extend(pending.iter().cloned());
            }
        }
        pending.clear();
    }
    claims
}

/// The `INV-` ids a spec actually verifies: ids claimed by a property the
/// spec's own TLC config checks. An id claimed by an unchecked property is
/// not covered.
#[must_use]
pub fn covered_invariants(spec: &ComponentSpec) -> BTreeSet<String> {
    let checked = checked_properties(&spec.cfg);
    property_invariants(&spec.tla)
        .into_iter()
        .filter(|(name, _)| checked.contains(name))
        .flat_map(|(_, ids)| ids)
        .collect()
}

/// The checked property names of a component's spec, for the report.
#[must_use]
pub fn covering_properties(spec: &ComponentSpec) -> Vec<String> {
    let checked = checked_properties(&spec.cfg);
    property_invariants(&spec.tla)
        .into_iter()
        .filter(|(name, _)| checked.contains(name))
        .map(|(name, _)| name)
        .collect()
}

/// The fail-closed findings of one component's declaration, decided before
/// any checker runs. `declared` is the requirements document's named
/// invariants (`None` when the PRD declares none, which is the recorded
/// MAMBO-3-62 skip — unknown-id checking is then not applicable).
#[must_use]
pub fn component_findings(component: &Component, declared: Option<&[String]>) -> Vec<String> {
    let name = &component.name;
    let mut findings = Vec::new();
    match component.formal {
        FormalRisk::Undeclared => {
            findings.push(format!(
                "{RULE_UNDECLARED_COMPONENT}: component {name:?} declares no formal-risk. \
                 Remedy: declare `\"formal\": \"required\"` or `\"formal\": \"none\"` with a \
                 one-line justification."
            ));
            return findings;
        }
        FormalRisk::None => {
            if component.justification.is_none() {
                findings.push(format!(
                    "{RULE_UNJUSTIFIED_SKIP}: component {name:?} declares `formal: none` without \
                     a one-line justification"
                ));
            }
            if !component.invariants.is_empty() {
                findings.push(format!(
                    "{RULE_UNJUSTIFIED_SKIP}: component {name:?} declares `formal: none` yet \
                     claims invariants {}; a claimed invariant must be verified by a spec",
                    component.invariants.join(", ")
                ));
            }
            return findings;
        }
        FormalRisk::Required => {}
    }
    if component.invariants.is_empty() {
        findings.push(format!(
            "{RULE_MISSING_SPEC}: component {name:?} declares `formal: required` but names no \
             `INV-` id for its spec to verify"
        ));
    }
    if let Some(ids) = declared {
        for id in &component.invariants {
            if !ids.iter().any(|declared| declared == id) {
                findings.push(format!(
                    "{RULE_UNKNOWN_INVARIANT}: component {name:?} names {id}, which the ratified \
                     requirements document does not declare"
                ));
            }
        }
    }
    let Some(spec) = component.spec.as_ref() else {
        findings.push(format!(
            "{RULE_MISSING_SPEC}: component {name:?} declares `formal: required` but ships no \
             TLA+ spec and TLC config"
        ));
        return findings;
    };
    let covered = covered_invariants(spec);
    for id in &component.invariants {
        if !covered.contains(id) {
            findings.push(format!(
                "{RULE_UNCOVERED_INVARIANT}: component {name:?} is behaviorally responsible for \
                 {id}, but no checked property of its spec `{}` names it. Remedy: annotate the \
                 property with `\\* {VERIFIES_MARKER} {id}` and check it in the config.",
                spec.module
            ));
        }
    }
    findings
}

/// Every declaration finding of a manifest, in component order.
#[must_use]
pub fn manifest_findings(manifest: &DesignManifest, declared: Option<&[String]>) -> Vec<String> {
    manifest
        .components
        .iter()
        .flat_map(|component| component_findings(component, declared))
        .collect()
}

/// Per-component outcome of the design-verify step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentStatus {
    /// `formal: required`, spec checked, every property held.
    Checked,
    /// `formal: none`, exempt by the declared justification.
    Skipped,
    /// The component's design did not verify (or could not be read).
    Failed,
}

impl ComponentStatus {
    /// The stable machine spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "checked" => Some(Self::Checked),
            "skipped" => Some(Self::Skipped),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// The step's verdict over the whole architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportStatus {
    /// Every `formal: required` component's spec checked clean.
    Passed,
    /// No component triggered the formal layer: the explicit, justified
    /// skip. No checker ran.
    Skipped,
    /// At least one fail-closed finding.
    Failed,
}

impl ReportStatus {
    /// The stable machine spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "passed" => Some(Self::Passed),
            "skipped" => Some(Self::Skipped),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// One component's line of the design-verify report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentReport {
    pub name: String,
    pub formal: FormalRisk,
    pub status: ComponentStatus,
    pub justification: Option<String>,
    pub invariants: Vec<String>,
    /// The checked properties that carry this component's invariant
    /// provenance.
    pub properties: Vec<String>,
    /// Content address of the checker transcript this component's verdict
    /// rests on — the evidence a PASS records on the program chain.
    pub transcript_digest: Option<String>,
    pub findings: Vec<String>,
}

/// The design-verify report: what the step decided, per component, and on
/// what evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignVerifyReport {
    pub status: ReportStatus,
    pub components: Vec<ComponentReport>,
    pub findings: Vec<String>,
}

impl DesignVerifyReport {
    /// A report that failed before any component could be read.
    #[must_use]
    pub fn refused(finding: String) -> Self {
        Self {
            status: ReportStatus::Failed,
            components: Vec::new(),
            findings: vec![finding],
        }
    }

    /// The machine form. The kind id travels in the bytes.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "schema_version": REPORT_KIND,
            "status": self.status.as_str(),
            "components": self
                .components
                .iter()
                .map(|component| json!({
                    "name": component.name,
                    "formal": component.formal.as_str(),
                    "status": component.status.as_str(),
                    "justification": component.justification,
                    "invariants": component.invariants,
                    "properties": component.properties,
                    "transcript_digest": component.transcript_digest,
                    "findings": component.findings,
                }))
                .collect::<Vec<_>>(),
            "findings": self.findings,
        })
    }

    /// Reads a stored report fail-closed: a document that is not exactly
    /// this kind is never honored as one.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| format!("{REPORT_KIND} is not valid JSON: {error}"))?;
        let object = value
            .as_object()
            .ok_or_else(|| format!("{REPORT_KIND} must be a JSON object"))?;
        match object.get("schema_version").and_then(Value::as_str) {
            Some(found) if found == REPORT_KIND => {}
            _ => return Err(format!("the document does not declare {REPORT_KIND}")),
        }
        let status = object
            .get("status")
            .and_then(Value::as_str)
            .and_then(ReportStatus::parse)
            .ok_or_else(|| format!("{REPORT_KIND} declares no recognized status"))?;
        let entries = object
            .get("components")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{REPORT_KIND} requires a components array"))?;
        let mut components = Vec::with_capacity(entries.len());
        for entry in entries {
            let fields = entry
                .as_object()
                .ok_or_else(|| format!("{REPORT_KIND} component entry must be an object"))?;
            let name = fields
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{REPORT_KIND} component entry requires a name"))?;
            let formal = match fields.get("formal").and_then(Value::as_str) {
                Some("required") => FormalRisk::Required,
                Some("none") => FormalRisk::None,
                _ => FormalRisk::Undeclared,
            };
            let status = fields
                .get("status")
                .and_then(Value::as_str)
                .and_then(ComponentStatus::parse)
                .ok_or_else(|| {
                    format!("{REPORT_KIND} component {name:?} declares no recognized status")
                })?;
            components.push(ComponentReport {
                name: name.to_owned(),
                formal,
                status,
                justification: fields
                    .get("justification")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                invariants: string_list(fields.get("invariants")),
                properties: string_list(fields.get("properties")),
                transcript_digest: fields
                    .get("transcript_digest")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                findings: string_list(fields.get("findings")),
            });
        }
        Ok(Self {
            status,
            components,
            findings: string_list(object.get("findings")),
        })
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{
        ComponentSpec, DesignVerifyReport, FormalRisk, RULE_MISSING_SPEC, RULE_NO_MANIFEST,
        RULE_UNCOVERED_INVARIANT, RULE_UNDECLARED_COMPONENT, RULE_UNJUSTIFIED_SKIP,
        RULE_UNKNOWN_INVARIANT, checked_properties, component_findings, covered_invariants,
        extract_manifest, parse_manifest, property_invariants,
    };

    const SPEC_TLA: &str = "---- MODULE Ledger ----\n\
         \\* verifies INV-1\n\
         NoDoubleSpend == TRUE\n\n\
         \\* verifies INV-2\n\
         Settles == TRUE\n\
         ====\n";
    const SPEC_CFG: &str = "SPECIFICATION Spec\nINVARIANT NoDoubleSpend\nPROPERTY Settles\n";

    fn manifest_block(body: &str) -> String {
        format!("# Architecture\n\n```design-manifest.v1\n{body}\n```\n\n## Risks\n")
    }

    #[test]
    fn an_architecture_spec_without_a_manifest_block_is_refused() {
        let error = extract_manifest("# Architecture\n\nNo declaration here.\n")
            .expect_err("an undeclared architecture is refused");
        assert!(error.starts_with(RULE_NO_MANIFEST), "{error}");
    }

    #[test]
    fn two_manifest_blocks_are_ambiguous() {
        let markdown = format!("{}{}", manifest_block("{}"), manifest_block("{}"));
        let error = extract_manifest(&markdown).expect_err("two blocks are refused");
        assert!(error.contains("2 `design-manifest.v1` blocks"), "{error}");
    }

    #[test]
    fn a_manifest_parses_its_components_and_specs() {
        let body = serde_json::json!({
            "schema_version": "design-manifest.v1",
            "components": [
                {
                    "name": "ledger",
                    "formal": "required",
                    "invariants": ["INV-1", "INV-2"],
                    "spec": {"module": "Ledger", "tla": SPEC_TLA, "cfg": SPEC_CFG}
                },
                {"name": "ui", "formal": "none", "justification": "stateless rendering"}
            ]
        })
        .to_string();
        let markdown = manifest_block(&body);
        let manifest = parse_manifest(&extract_manifest(&markdown).expect("one block"))
            .expect("a well-formed manifest parses");
        assert_eq!(manifest.components.len(), 2);
        assert_eq!(manifest.components[0].formal, FormalRisk::Required);
        assert_eq!(manifest.components[1].formal, FormalRisk::None);
        assert!(!manifest.is_all_skipped());
    }

    #[test]
    fn an_unsupported_key_refuses_the_whole_manifest() {
        let body = serde_json::json!({
            "schema_version": "design-manifest.v1",
            "components": [{"name": "a", "formal": "none", "justification": "x", "extra": 1}]
        })
        .to_string();
        let error = parse_manifest(&body).expect_err("unsupported keys are refused");
        assert!(error.contains("unsupported key \"extra\""), "{error}");
    }

    #[test]
    fn only_properties_the_config_checks_cover_an_invariant() {
        assert_eq!(
            checked_properties(SPEC_CFG),
            ["NoDoubleSpend", "Settles"]
                .into_iter()
                .map(str::to_owned)
                .collect()
        );
        let claims = property_invariants(SPEC_TLA);
        assert_eq!(claims["NoDoubleSpend"], vec!["INV-1".to_owned()]);
        let spec = ComponentSpec {
            module: "Ledger".to_owned(),
            tla: SPEC_TLA.to_owned(),
            cfg: "SPECIFICATION Spec\nINVARIANT NoDoubleSpend\n".to_owned(),
        };
        // `Settles` is annotated but unchecked, so INV-2 is not covered.
        assert_eq!(
            covered_invariants(&spec),
            ["INV-1".to_owned()].into_iter().collect()
        );
    }

    #[test]
    fn declaration_findings_name_the_component_and_the_id() {
        let undeclared = super::Component {
            name: "ledger".to_owned(),
            formal: FormalRisk::Undeclared,
            justification: None,
            invariants: Vec::new(),
            spec: None,
        };
        let findings = component_findings(&undeclared, None);
        assert!(
            findings[0].starts_with(RULE_UNDECLARED_COMPONENT),
            "{findings:?}"
        );
        assert!(findings[0].contains("\"ledger\""), "{findings:?}");

        let unjustified = super::Component {
            formal: FormalRisk::None,
            ..undeclared.clone()
        };
        assert!(
            component_findings(&unjustified, None)[0].starts_with(RULE_UNJUSTIFIED_SKIP),
            "a formal: none component must justify its skip"
        );

        let specless = super::Component {
            formal: FormalRisk::Required,
            invariants: vec!["INV-1".to_owned()],
            ..undeclared.clone()
        };
        assert!(
            component_findings(&specless, Some(&["INV-1".to_owned()]))[0]
                .starts_with(RULE_MISSING_SPEC),
            "a formal: required component must ship its spec"
        );

        let uncovered = super::Component {
            formal: FormalRisk::Required,
            invariants: vec!["INV-3".to_owned()],
            spec: Some(ComponentSpec {
                module: "Ledger".to_owned(),
                tla: SPEC_TLA.to_owned(),
                cfg: SPEC_CFG.to_owned(),
            }),
            ..undeclared
        };
        let findings = component_findings(&uncovered, Some(&["INV-3".to_owned()]));
        assert!(
            findings
                .iter()
                .any(|finding| finding.starts_with(RULE_UNCOVERED_INVARIANT)
                    && finding.contains("INV-3")),
            "{findings:?}"
        );
        let unknown = component_findings(&uncovered, Some(&["INV-1".to_owned()]));
        assert!(
            unknown
                .iter()
                .any(|finding| finding.starts_with(RULE_UNKNOWN_INVARIANT)),
            "{unknown:?}"
        );
    }

    #[test]
    fn a_report_round_trips_and_refuses_a_foreign_document() {
        let report = DesignVerifyReport::refused("DV001: nothing declared".to_owned());
        let bytes = serde_json::to_vec(&report.to_json()).expect("report serializes");
        let parsed = DesignVerifyReport::parse(&bytes).expect("round trip");
        assert_eq!(parsed, report);
        let error = DesignVerifyReport::parse(br#"{"schema_version": "harness-spec.v1"}"#)
            .expect_err("a foreign kind is never honored");
        assert!(error.contains("design-verify-report.v1"), "{error}");
    }
}
