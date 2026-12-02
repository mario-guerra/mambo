//! Program decomposition DAG manifest (SALSA-3-35, ADR-0012 §Decision
//! items 3-4): the typed `program-dag.v0` document the decomposition
//! stage emits alongside its ticket files, plus the deterministic
//! structural validation the stage runs over its own output before
//! emission. The validation is pure data-in/diagnostics-out: no IO, no
//! network, no model. Graph checks are plain std-only code.
//!
//! The manifest carries: the program-scoped ticket namespace, the ticket
//! list (id, path, title, risk tier, budget allocation), dependency
//! edges, and a traceability map from every P0 PRD requirement line to
//! the tickets that cover it.

use crate::RiskTier;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Declared schema version of the decomposition DAG manifest.
pub const PROGRAM_DAG_SCHEMA_VERSION: &str = "program-dag.v0";

/// The decomposition DAG manifest: one per decomposition artifact tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramDagManifest {
    /// Always [`PROGRAM_DAG_SCHEMA_VERSION`].
    pub schema_version: String,
    /// Program-scoped ticket id namespace, e.g. `MAMBO-71`. Every ticket
    /// id in the manifest is `{namespace}-{digits}`.
    pub ticket_namespace: String,
    /// The decomposed tickets, in build order.
    pub tickets: Vec<DagTicket>,
    /// Dependency edges: `from` depends on `to`.
    #[serde(default)]
    pub edges: Vec<DagEdge>,
    /// Traceability: each P0 PRD requirement line, verbatim, to the ids
    /// of the tickets that cover it.
    pub p0_coverage: BTreeMap<String, Vec<String>>,
}

/// One decomposed ticket in the manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DagTicket {
    /// Program-scoped id, `{ticket_namespace}-{digits}`.
    pub id: String,
    /// File path within the decomposition artifact tree.
    pub path: String,
    /// Ticket title (the text after the id in the H1 line).
    pub title: String,
    /// Per-ticket risk tier.
    pub risk_tier: RiskTier,
    /// Per-ticket budget allocation in USD, within the epic envelope.
    pub budget_usd: f64,
}

/// One dependency edge: `from` depends on `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DagEdge {
    pub from: String,
    pub to: String,
}

/// One violation of the DAG structural contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagViolation {
    /// Stable rule id, e.g. `"DAG004"`.
    pub rule: &'static str,
    /// What is wrong, specific to this finding.
    pub message: String,
}

impl DagViolation {
    fn new(rule: &'static str, message: impl Into<String>) -> Self {
        Self {
            rule,
            message: message.into(),
        }
    }
}

/// Deterministic structural validation of a decomposition DAG manifest:
/// declared schema version, namespace-scoped unique ticket ids, resolving
/// edges, acyclicity, budget allocations summing within the epic
/// envelope, and total P0 coverage. Returns every violation found.
#[must_use]
pub fn validate_dag(
    manifest: &ProgramDagManifest,
    envelope_budget_usd: f64,
    p0_requirements: &[String],
) -> Vec<DagViolation> {
    let mut violations = Vec::new();
    if manifest.schema_version != PROGRAM_DAG_SCHEMA_VERSION {
        violations.push(DagViolation::new(
            "DAG001",
            format!(
                "schema_version is {:?}, expected {PROGRAM_DAG_SCHEMA_VERSION:?}",
                manifest.schema_version
            ),
        ));
    }
    violations.extend(check_tickets(manifest));
    violations.extend(check_edges(manifest));
    violations.extend(check_acyclic(manifest));
    violations.extend(check_budgets(manifest, envelope_budget_usd));
    violations.extend(check_p0_coverage(manifest, p0_requirements));
    violations
}

/// DAG002: tickets exist; ids are unique, namespace-scoped
/// (`{namespace}-{digits}`); paths are unique and non-empty.
fn check_tickets(manifest: &ProgramDagManifest) -> Vec<DagViolation> {
    let mut violations = Vec::new();
    if manifest.tickets.is_empty() {
        violations.push(DagViolation::new("DAG002", "manifest declares no tickets"));
    }
    if manifest.ticket_namespace.is_empty() {
        violations.push(DagViolation::new("DAG002", "ticket_namespace is empty"));
    }
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for ticket in &manifest.tickets {
        if !ids.insert(ticket.id.as_str()) {
            violations.push(DagViolation::new(
                "DAG002",
                format!("duplicate ticket id {}", ticket.id),
            ));
        }
        let in_namespace = ticket
            .id
            .strip_prefix(&manifest.ticket_namespace)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()));
        if !in_namespace {
            violations.push(DagViolation::new(
                "DAG002",
                format!(
                    "ticket id {} is not in the program namespace {}-<digits>",
                    ticket.id, manifest.ticket_namespace
                ),
            ));
        }
        if ticket.path.is_empty() {
            violations.push(DagViolation::new(
                "DAG002",
                format!("ticket {} has an empty path", ticket.id),
            ));
        } else if !paths.insert(ticket.path.as_str()) {
            violations.push(DagViolation::new(
                "DAG002",
                format!("duplicate ticket path {}", ticket.path),
            ));
        }
    }
    violations
}

/// DAG003: every edge endpoint names a declared ticket; no self-edges.
fn check_edges(manifest: &ProgramDagManifest) -> Vec<DagViolation> {
    let ids: BTreeSet<&str> = manifest
        .tickets
        .iter()
        .map(|ticket| ticket.id.as_str())
        .collect();
    let mut violations = Vec::new();
    for edge in &manifest.edges {
        for endpoint in [&edge.from, &edge.to] {
            if !ids.contains(endpoint.as_str()) {
                violations.push(DagViolation::new(
                    "DAG003",
                    format!(
                        "edge {} -> {} names undeclared ticket {endpoint}",
                        edge.from, edge.to
                    ),
                ));
            }
        }
        if edge.from == edge.to {
            violations.push(DagViolation::new(
                "DAG003",
                format!("edge {} -> {} is a self-dependency", edge.from, edge.to),
            ));
        }
    }
    violations
}

/// DAG004: the dependency graph is acyclic (Kahn's algorithm over the
/// resolving edges; unresolved edges are DAG003's business).
fn check_acyclic(manifest: &ProgramDagManifest) -> Vec<DagViolation> {
    let ids: BTreeSet<&str> = manifest
        .tickets
        .iter()
        .map(|ticket| ticket.id.as_str())
        .collect();
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut in_degree: BTreeMap<&str, usize> = ids.iter().map(|id| (*id, 0)).collect();
    for edge in &manifest.edges {
        let (from, to) = (edge.from.as_str(), edge.to.as_str());
        if from == to || !ids.contains(from) || !ids.contains(to) {
            continue;
        }
        dependents.entry(to).or_default().push(from);
        *in_degree.entry(from).or_insert(0) += 1;
    }
    let mut ready: Vec<&str> = in_degree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(id, _)| *id)
        .collect();
    let mut resolved = 0_usize;
    while let Some(id) = ready.pop() {
        resolved += 1;
        for dependent in dependents.get(id).map(Vec::as_slice).unwrap_or_default() {
            let degree = in_degree.entry(dependent).or_insert(0);
            *degree -= 1;
            if *degree == 0 {
                ready.push(dependent);
            }
        }
    }
    if resolved < in_degree.len() {
        let cyclic: Vec<&str> = in_degree
            .iter()
            .filter(|(_, degree)| **degree > 0)
            .map(|(id, _)| *id)
            .collect();
        return vec![DagViolation::new(
            "DAG004",
            format!(
                "dependency graph contains a cycle through {}",
                cyclic.join(", ")
            ),
        )];
    }
    Vec::new()
}

/// DAG005: every allocation is positive and the sum stays within the
/// epic envelope (half-cent tolerance, matching the PRD budget echo).
fn check_budgets(manifest: &ProgramDagManifest, envelope_budget_usd: f64) -> Vec<DagViolation> {
    let mut violations = Vec::new();
    for ticket in &manifest.tickets {
        if ticket.budget_usd <= 0.0 || ticket.budget_usd.is_nan() {
            violations.push(DagViolation::new(
                "DAG005",
                format!(
                    "ticket {} budget allocation {} is not positive",
                    ticket.id, ticket.budget_usd
                ),
            ));
        }
    }
    let total: f64 = manifest
        .tickets
        .iter()
        .map(|ticket| ticket.budget_usd)
        .sum();
    if total > envelope_budget_usd + 0.005 {
        violations.push(DagViolation::new(
            "DAG005",
            format!(
                "ticket budget allocations sum to ${total:.2}, exceeding the epic \
                 envelope ${envelope_budget_usd:.2}"
            ),
        ));
    }
    violations
}

/// DAG006: every P0 PRD requirement maps to at least one declared
/// ticket, and the map names no unknown requirements or tickets.
fn check_p0_coverage(
    manifest: &ProgramDagManifest,
    p0_requirements: &[String],
) -> Vec<DagViolation> {
    let ids: BTreeSet<&str> = manifest
        .tickets
        .iter()
        .map(|ticket| ticket.id.as_str())
        .collect();
    let requirements: BTreeSet<&str> = p0_requirements.iter().map(String::as_str).collect();
    let mut violations = Vec::new();
    for requirement in &requirements {
        let covered = manifest
            .p0_coverage
            .get(*requirement)
            .is_some_and(|tickets| {
                !tickets.is_empty() && tickets.iter().all(|id| ids.contains(id.as_str()))
            });
        if !covered {
            violations.push(DagViolation::new(
                "DAG006",
                format!(
                    "P0 requirement is not covered by at least one declared ticket: \
                     {requirement}"
                ),
            ));
        }
    }
    for (requirement, tickets) in &manifest.p0_coverage {
        if !requirements.contains(requirement.as_str()) {
            violations.push(DagViolation::new(
                "DAG006",
                format!("coverage map names an unknown P0 requirement: {requirement}"),
            ));
        }
        for id in tickets {
            if !ids.contains(id.as_str()) {
                violations.push(DagViolation::new(
                    "DAG006",
                    format!("coverage of {requirement:?} names undeclared ticket {id}"),
                ));
            }
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket(id: &str, budget_usd: f64) -> DagTicket {
        DagTicket {
            id: id.to_owned(),
            path: format!("tickets/{id}.md"),
            title: format!("Ticket {id}"),
            risk_tier: RiskTier::T1,
            budget_usd,
        }
    }

    fn edge(from: &str, to: &str) -> DagEdge {
        DagEdge {
            from: from.to_owned(),
            to: to.to_owned(),
        }
    }

    fn requirement() -> String {
        "- P0: The gadget MUST frobnicate.".to_owned()
    }

    fn conforming() -> ProgramDagManifest {
        ProgramDagManifest {
            schema_version: PROGRAM_DAG_SCHEMA_VERSION.to_owned(),
            ticket_namespace: "MAMBO-71".to_owned(),
            tickets: vec![ticket("MAMBO-71-01", 4.0), ticket("MAMBO-71-02", 5.0)],
            edges: vec![edge("MAMBO-71-02", "MAMBO-71-01")],
            p0_coverage: [(requirement(), vec!["MAMBO-71-01".to_owned()])]
                .into_iter()
                .collect(),
        }
    }

    fn rules(manifest: &ProgramDagManifest) -> Vec<&'static str> {
        validate_dag(manifest, 10.0, &[requirement()])
            .into_iter()
            .map(|violation| violation.rule)
            .collect()
    }

    #[test]
    fn conforming_manifest_yields_no_violations() {
        assert_eq!(validate_dag(&conforming(), 10.0, &[requirement()]), vec![]);
    }

    #[test]
    fn round_trips_through_serde() {
        let manifest = conforming();
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let parsed: ProgramDagManifest = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed, manifest);
    }

    #[test]
    fn unknown_fields_are_refused_at_parse() {
        let mut value = serde_json::to_value(conforming()).unwrap();
        value["surprise"] = serde_json::json!(true);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(serde_json::from_slice::<ProgramDagManifest>(&bytes).is_err());
    }

    // AC3 table: cycle, dangling edge, over-envelope sum, uncovered P0.
    #[test]
    fn table_of_refused_fixtures() {
        let cycle = {
            let mut manifest = conforming();
            manifest.edges = vec![
                edge("MAMBO-71-01", "MAMBO-71-02"),
                edge("MAMBO-71-02", "MAMBO-71-01"),
            ];
            manifest
        };
        let dangling = {
            let mut manifest = conforming();
            manifest.edges = vec![edge("MAMBO-71-02", "MAMBO-71-09")];
            manifest
        };
        let over_envelope = {
            let mut manifest = conforming();
            manifest.tickets = vec![ticket("MAMBO-71-01", 8.0), ticket("MAMBO-71-02", 8.0)];
            manifest
        };
        let uncovered = {
            let mut manifest = conforming();
            manifest.p0_coverage.clear();
            manifest
        };
        let table: Vec<(&str, ProgramDagManifest, &str)> = vec![
            ("cycle", cycle, "DAG004"),
            ("dangling edge", dangling, "DAG003"),
            ("over-envelope sum", over_envelope, "DAG005"),
            ("uncovered P0", uncovered, "DAG006"),
        ];
        for (case, manifest, expected) in table {
            let fired = rules(&manifest);
            assert!(
                fired.contains(&expected),
                "{case}: expected {expected} in {fired:?}"
            );
        }
    }

    #[test]
    fn wrong_schema_version_fires_dag001() {
        let mut manifest = conforming();
        manifest.schema_version = "program-dag.v1".to_owned();
        assert!(rules(&manifest).contains(&"DAG001"));
    }

    #[test]
    fn duplicate_and_out_of_namespace_ids_fire_dag002() {
        let mut manifest = conforming();
        manifest.tickets = vec![ticket("MAMBO-71-01", 2.0), ticket("MAMBO-71-01", 2.0)];
        assert!(rules(&manifest).contains(&"DAG002"));
        let mut manifest = conforming();
        manifest.tickets[0].id = "SALSA-9-99".to_owned();
        assert!(rules(&manifest).contains(&"DAG002"));
    }

    #[test]
    fn self_edge_fires_dag003() {
        let mut manifest = conforming();
        manifest.edges = vec![edge("MAMBO-71-01", "MAMBO-71-01")];
        assert!(rules(&manifest).contains(&"DAG003"));
    }

    #[test]
    fn nonpositive_allocation_fires_dag005() {
        let mut manifest = conforming();
        manifest.tickets[0].budget_usd = 0.0;
        assert!(rules(&manifest).contains(&"DAG005"));
    }

    #[test]
    fn coverage_naming_unknown_ticket_fires_dag006() {
        let mut manifest = conforming();
        manifest.p0_coverage = [(requirement(), vec!["MAMBO-71-09".to_owned()])]
            .into_iter()
            .collect();
        assert!(rules(&manifest).contains(&"DAG006"));
    }
}
