//! Execution v2 feature sessions (MAMBO-V2-05; spec
//! `docs/architecture/execution-v2-coherent-sessions.md` §3, §6, §7, §11;
//! ADR-0015 R2).
//!
//! A **feature session** is the v2 dispatch unit: one session per ratified
//! feature ticket (the V2-04 planner output validated by
//! [`crate::execution::tickets::validate_feature_ticket`]), carrying a
//! budget sub-envelope ratified with the ticket (default $75 when the
//! ratification names none).
//!
//! Three lanes live here as pure derivations plus measure grammars; the
//! driver records them on the program chain exactly like the existing
//! lineage/control/park narrations:
//!
//! 1. **Seam checks at dispatch (spec §3/§6, gap #114):** before any
//!    dispatch, the program's feature tickets must be mutually consistent —
//!    every consumed seam has a provider among the program's tickets, the
//!    provider is reachable through the ratified dependency edges, and no
//!    two features overlap on a deliverable path. Refusal is fail-closed
//!    and names the conflict.
//! 2. **`amend-edge` operator verb (spec §3/§6):** a discovered seam edge
//!    is recorded on a parked/escalated program without replanning, as an
//!    operator-verb evidence record whose measure grammar round-trips.
//! 3. **Engine-native grant lane (ADR-0015 R2, standing policy):** within
//!    the program-ratified ceiling the engine grants and records session
//!    sub-envelope raises WITHOUT parking; at the ceiling the session
//!    checkpoints and parks with its publication branch, continuity
//!    ledger, and per-clause state preserved on the park record (work is
//!    never vaporized — gap #91).

use contracts::program_dag::DagEdge;

use crate::execution::tickets::FeatureTicket;
use crate::program_authority::ProgramAuthority;

/// Default session sub-envelope when the ratification names none
/// (spec §7/§11: "Sub-envelope default $75").
pub const SESSION_SUB_ENVELOPE_DEFAULT_USD: f64 = 75.0;

/// Measure prefix of an engine-native session sub-envelope grant:
/// `program-dispatch session-grant <member-id> raise=<usd> envelope=<usd>`.
pub const SESSION_GRANT_MEASURE_PREFIX: &str = "program-dispatch session-grant ";

/// Measure prefix of a session checkpoint entry on a ceiling park record:
/// `program-dispatch session-checkpoint <member-id> <key>=<value>` where
/// `<key>` is `branch`, `ledger`, or `clause` (value `<clause-id>:<state>`).
pub const SESSION_CHECKPOINT_MEASURE_PREFIX: &str = "program-dispatch session-checkpoint ";

/// Measure prefix of an `amend-edge` operator-verb record:
/// `program-dispatch amend-edge add|remove <from> <to>`.
pub const AMEND_EDGE_MEASURE_PREFIX: &str = "program-dispatch amend-edge ";

/// The approvals-array gate of an engine-native session grant record. The
/// grant exercises the standing authority the operator ratified (ADR-0015
/// R2), so its `approved_digest` is the ratified authority digest and its
/// approver is the Gate D approver of record.
pub const SESSION_GRANT_GATE: &str = "session-sub-envelope";

/// One ratified feature ticket of a program, keyed by its member id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramFeatureTicket {
    pub member_id: String,
    pub ticket: FeatureTicket,
}

/// One feature session: the dispatch unit of a v2 program. Exactly one
/// session exists per feature ticket.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureSession {
    pub member_id: String,
    /// The ratified sub-envelope: the member's ratified budget allocation
    /// when one is named, [`SESSION_SUB_ENVELOPE_DEFAULT_USD`] otherwise.
    pub sub_envelope_usd: f64,
}

/// Plans the program's feature sessions: one session per feature ticket,
/// sub-envelope ratified with the ticket (the authority member's budget
/// allocation) or the $75 default when the ratification names none.
#[must_use]
pub fn plan_feature_sessions(
    authority: &ProgramAuthority,
    tickets: &[ProgramFeatureTicket],
) -> Vec<FeatureSession> {
    tickets
        .iter()
        .map(|ticket| {
            let ratified = authority
                .members
                .iter()
                .find(|member| member.id == ticket.member_id)
                .map(|member| member.budget_usd)
                .filter(|budget| *budget > 0.0);
            FeatureSession {
                member_id: ticket.member_id.clone(),
                sub_envelope_usd: ratified.unwrap_or(SESSION_SUB_ENVELOPE_DEFAULT_USD),
            }
        })
        .collect()
}

/// The seam name of one `name: description` declaration entry.
fn seam_name(entry: &str) -> &str {
    entry.split_once(':').map_or(entry, |(name, _)| name).trim()
}

/// A fail-closed planning conflict across the program's feature tickets
/// (spec §3/§6, gap #114). Every variant names the conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeamConflict {
    /// A consumed seam has no provider among the program's tickets. Not
    /// amendable: only replanning can produce the missing provider.
    UnprovidedSeam { consumer: String, seam: String },
    /// A consumed seam's provider exists but is not a dependency ancestor
    /// of the consumer — a discovered edge, recordable with `amend-edge`
    /// without replanning.
    MissingSeamEdge {
        consumer: String,
        provider: String,
        seam: String,
    },
    /// Two features declare overlapping deliverable paths — a planning
    /// conflict surfaced at dispatch, not a merge surprise.
    DeliverablePathOverlap {
        first: String,
        first_path: String,
        second: String,
        second_path: String,
    },
}

impl std::fmt::Display for SeamConflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnprovidedSeam { consumer, seam } => write!(
                formatter,
                "feature {consumer} consumes seam {seam:?}, which no feature ticket of this \
                 program provides; the ticket set is inconsistent and must be replanned"
            ),
            Self::MissingSeamEdge {
                consumer,
                provider,
                seam,
            } => write!(
                formatter,
                "feature {consumer} consumes seam {seam:?} provided by {provider}, but no \
                 ratified dependency path makes {provider} an ancestor of {consumer}; record \
                 the discovered edge with `mambo program amend-edge <program-id> {consumer} \
                 {provider}` instead of replanning"
            ),
            Self::DeliverablePathOverlap {
                first,
                first_path,
                second,
                second_path,
            } => write!(
                formatter,
                "features {first} and {second} overlap on deliverable paths ({first_path:?} \
                 vs {second_path:?}); the split is a planning conflict, not a merge surprise"
            ),
        }
    }
}

/// Whether two deliverable path patterns can name a common file. Segments
/// are compared left to right: `**` matches any remainder, `*` matches
/// exactly one segment, and a bare literal prefix does NOT overlap a
/// longer path (a file never contains another file).
#[must_use]
pub fn paths_overlap(first: &str, second: &str) -> bool {
    fn segments(path: &str) -> Vec<&str> {
        path.split('/')
            .filter(|segment| !segment.is_empty())
            .collect()
    }
    fn overlap(a: &[&str], b: &[&str]) -> bool {
        match (a.first(), b.first()) {
            (None, None) => true,
            (Some(&"**"), _) | (_, Some(&"**")) => true,
            (None, Some(_)) | (Some(_), None) => false,
            (Some(&first_a), Some(&first_b)) => {
                let head_matches = first_a == "*"
                    || first_b == "*"
                    || first_a == first_b
                    || segment_glob_matches(first_a, first_b)
                    || segment_glob_matches(first_b, first_a);
                head_matches && overlap(&a[1..], &b[1..])
            }
        }
    }
    /// One-segment glob: `*` inside a segment matches any run of
    /// non-separator characters.
    fn segment_glob_matches(pattern: &str, literal: &str) -> bool {
        if !pattern.contains('*') {
            return pattern == literal;
        }
        let mut remainder = literal;
        let mut parts = pattern.split('*').peekable();
        let mut first = true;
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                // Last part must be a suffix.
                return part.is_empty() || remainder.ends_with(part);
            }
            if first {
                let Some(rest) = remainder.strip_prefix(part) else {
                    return false;
                };
                remainder = rest;
                first = false;
            } else if let Some(at) = remainder.find(part) {
                remainder = &remainder[at + part.len()..];
            } else {
                return false;
            }
        }
        true
    }
    overlap(&segments(first), &segments(second))
}

/// Validates that the program's feature tickets are mutually consistent
/// (spec §3/§6): every consumed seam has a provider among the program's
/// tickets, every provider is a dependency ancestor of its consumer per
/// the (possibly amended) edges, and no two features overlap on a
/// deliverable path. Fail-closed: the first conflict in member order is
/// returned, named.
pub fn check_program_seams(
    tickets: &[ProgramFeatureTicket],
    edges: &[DagEdge],
) -> Result<(), SeamConflict> {
    // Deliverable-path overlaps between DISTINCT features.
    for (index, first) in tickets.iter().enumerate() {
        for second in &tickets[index + 1..] {
            for first_path in &first.ticket.deliverable_paths {
                for second_path in &second.ticket.deliverable_paths {
                    if paths_overlap(first_path, second_path) {
                        return Err(SeamConflict::DeliverablePathOverlap {
                            first: first.member_id.clone(),
                            first_path: first_path.clone(),
                            second: second.member_id.clone(),
                            second_path: second_path.clone(),
                        });
                    }
                }
            }
        }
    }
    // Every consumed seam has a provider, and the provider is an ancestor.
    for consumer in tickets {
        for consumed in &consumer.ticket.consumes {
            let name = seam_name(consumed);
            if name.eq_ignore_ascii_case("none") {
                continue;
            }
            let provider = tickets.iter().find(|candidate| {
                candidate
                    .ticket
                    .provides
                    .iter()
                    .any(|provided| seam_name(provided) == name)
            });
            let Some(provider) = provider else {
                return Err(SeamConflict::UnprovidedSeam {
                    consumer: consumer.member_id.clone(),
                    seam: name.to_owned(),
                });
            };
            if provider.member_id == consumer.member_id {
                continue;
            }
            if !depends_transitively(edges, &consumer.member_id, &provider.member_id) {
                return Err(SeamConflict::MissingSeamEdge {
                    consumer: consumer.member_id.clone(),
                    provider: provider.member_id.clone(),
                    seam: name.to_owned(),
                });
            }
        }
    }
    Ok(())
}

/// Whether `from` depends on `to` through the edge set, transitively.
pub(crate) fn depends_transitively(edges: &[DagEdge], from: &str, to: &str) -> bool {
    let mut frontier = vec![from];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(current) = frontier.pop() {
        for edge in edges {
            if edge.from == current && seen.insert(edge.to.as_str()) {
                if edge.to == to {
                    return true;
                }
                frontier.push(edge.to.as_str());
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// amend-edge operator verb (spec §3/§6)
// ---------------------------------------------------------------------------

/// The direction of one seam-edge amendment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeAmendmentAction {
    Add,
    Remove,
}

impl EdgeAmendmentAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Remove => "remove",
        }
    }
}

/// One operator seam-edge amendment: `from` depends on `to`, exactly the
/// [`DagEdge`] orientation. Recorded on the program chain as an
/// operator-verb evidence record whose measure round-trips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeAmendment {
    pub action: EdgeAmendmentAction,
    pub from: String,
    pub to: String,
}

impl EdgeAmendment {
    /// The measure recorded on the program chain.
    #[must_use]
    pub fn measure(&self) -> String {
        format!(
            "{AMEND_EDGE_MEASURE_PREFIX}{} {} {}",
            self.action.as_str(),
            self.from,
            self.to
        )
    }

    /// Parses one amend-edge measure back into its fields.
    #[must_use]
    pub fn parse(measure: &str) -> Option<Self> {
        let rest = measure.strip_prefix(AMEND_EDGE_MEASURE_PREFIX)?;
        let mut fields = rest.split(' ');
        let action = match fields.next()? {
            "add" => EdgeAmendmentAction::Add,
            "remove" => EdgeAmendmentAction::Remove,
            _ => return None,
        };
        let from = fields.next()?;
        let to = fields.next()?;
        if fields.next().is_some() || from.is_empty() || to.is_empty() {
            return None;
        }
        Some(Self {
            action,
            from: from.to_owned(),
            to: to.to_owned(),
        })
    }
}

/// Folds recorded amendments over the ratified edges, in record order: an
/// add appends (idempotently), a remove deletes every matching edge. The
/// result is the edge set every derivation consumes — amendments are
/// evidence, never a manifest rewrite.
#[must_use]
pub fn apply_edge_amendments(
    mut edges: Vec<DagEdge>,
    amendments: impl IntoIterator<Item = EdgeAmendment>,
) -> Vec<DagEdge> {
    for amendment in amendments {
        match amendment.action {
            EdgeAmendmentAction::Add => {
                if !edges
                    .iter()
                    .any(|edge| edge.from == amendment.from && edge.to == amendment.to)
                {
                    edges.push(DagEdge {
                        from: amendment.from,
                        to: amendment.to,
                    });
                }
            }
            EdgeAmendmentAction::Remove => {
                edges.retain(|edge| !(edge.from == amendment.from && edge.to == amendment.to));
            }
        }
    }
    edges
}

// ---------------------------------------------------------------------------
// Engine-native grant lane (ADR-0015 R2)
// ---------------------------------------------------------------------------

/// Per-clause bar state preserved on a ceiling park record, so the
/// operator's raise-and-resume continues exactly where the session parked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionClauseState {
    /// Clause identifier (no spaces — enforced by the measure builder).
    pub clause: String,
    /// The clause's recorded state word (e.g. `met`, `unmet`, `untested`).
    pub state: String,
}

/// Everything a parked session preserves (spec §7: work is never
/// vaporized): the publication branch, the continuity ledger digest, and
/// the per-clause bar state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCheckpoint {
    pub publication_branch: String,
    pub continuity_ledger_digest: String,
    pub clauses: Vec<SessionClauseState>,
}

/// Exactly one derived action for a session sub-envelope raise request.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionGrantDecision {
    /// Within the program-ratified ceiling: grant and record the raise,
    /// no park (ADR-0015 R2 standing policy).
    Grant { new_sub_envelope_usd: f64 },
    /// At the ceiling: the session checkpoints and parks with its work
    /// preserved on the park record.
    ParkAtCeiling {
        sub_envelope_usd: f64,
        raise_usd: f64,
        spent_usd: f64,
        ceiling_usd: f64,
    },
}

/// Derives the engine's grant decision for one session sub-envelope raise
/// (ADR-0015 R2). The ceiling is the program-ratified bound (the effective
/// epic envelope); a raise the ceiling still covers is granted without
/// parking, a raise it cannot cover parks the session at the ceiling.
/// Non-positive and non-finite raises never grant.
#[must_use]
pub fn derive_session_grant(
    sub_envelope_usd: f64,
    raise_usd: f64,
    spent_usd: f64,
    ceiling_usd: f64,
) -> SessionGrantDecision {
    if raise_usd.is_finite() && raise_usd > 0.0 && spent_usd + raise_usd <= ceiling_usd {
        SessionGrantDecision::Grant {
            new_sub_envelope_usd: sub_envelope_usd + raise_usd,
        }
    } else {
        SessionGrantDecision::ParkAtCeiling {
            sub_envelope_usd,
            raise_usd,
            spent_usd,
            ceiling_usd,
        }
    }
}

/// The grant measure recorded on the program chain:
/// `program-dispatch session-grant <member-id> raise=<usd> envelope=<usd>`.
#[must_use]
pub fn session_grant_measure(member_id: &str, raise_usd: f64, new_sub_envelope_usd: f64) -> String {
    format!(
        "{SESSION_GRANT_MEASURE_PREFIX}{member_id} raise={raise_usd:.2} \
         envelope={new_sub_envelope_usd:.2}"
    )
}

/// Parses one session grant measure into
/// `(member id, raise usd, new sub-envelope usd)`.
#[must_use]
pub fn parse_session_grant_measure(measure: &str) -> Option<(String, f64, f64)> {
    let rest = measure.strip_prefix(SESSION_GRANT_MEASURE_PREFIX)?;
    let mut fields = rest.split(' ');
    let member_id = fields.next()?;
    let raise = fields.next()?.strip_prefix("raise=")?.parse::<f64>().ok()?;
    let envelope = fields
        .next()?
        .strip_prefix("envelope=")?
        .parse::<f64>()
        .ok()?;
    if fields.next().is_some() || member_id.is_empty() || !raise.is_finite() {
        return None;
    }
    Some((member_id.to_owned(), raise, envelope))
}

/// Builds the checkpoint measures a ceiling park record carries: one
/// `branch=`, one `ledger=`, and one `clause=` entry per clause. Values
/// containing spaces are refused — the grammar is space-delimited and a
/// checkpoint that cannot round-trip must not be recorded.
pub fn session_checkpoint_measures(
    member_id: &str,
    checkpoint: &SessionCheckpoint,
) -> Result<Vec<String>, String> {
    for (field, value) in [
        ("member id", member_id),
        ("publication branch", &checkpoint.publication_branch),
        (
            "continuity ledger digest",
            &checkpoint.continuity_ledger_digest,
        ),
    ] {
        if value.is_empty() || value.contains(' ') {
            return Err(format!(
                "session checkpoint {field} {value:?} must be non-empty and space-free"
            ));
        }
    }
    let mut measures = vec![
        format!(
            "{SESSION_CHECKPOINT_MEASURE_PREFIX}{member_id} branch={}",
            checkpoint.publication_branch
        ),
        format!(
            "{SESSION_CHECKPOINT_MEASURE_PREFIX}{member_id} ledger={}",
            checkpoint.continuity_ledger_digest
        ),
    ];
    for clause in &checkpoint.clauses {
        if clause.clause.is_empty()
            || clause.clause.contains(' ')
            || clause.clause.contains(':')
            || clause.state.is_empty()
            || clause.state.contains(' ')
        {
            return Err(format!(
                "session checkpoint clause {:?} state {:?} must be non-empty, space-free, \
                 and colon-free in the clause id",
                clause.clause, clause.state
            ));
        }
        measures.push(format!(
            "{SESSION_CHECKPOINT_MEASURE_PREFIX}{member_id} clause={}:{}",
            clause.clause, clause.state
        ));
    }
    Ok(measures)
}

/// Reads one member's checkpoint back off a park record's measures. The
/// checkpoint exists only when both the branch and the ledger entries are
/// present; clauses keep their recorded order.
#[must_use]
pub fn parse_session_checkpoint(member_id: &str, measures: &[String]) -> Option<SessionCheckpoint> {
    let mut branch = None;
    let mut ledger = None;
    let mut clauses = Vec::new();
    let member_prefix = format!("{SESSION_CHECKPOINT_MEASURE_PREFIX}{member_id} ");
    for measure in measures {
        let Some(entry) = measure.strip_prefix(&member_prefix) else {
            continue;
        };
        if let Some(value) = entry.strip_prefix("branch=") {
            branch = Some(value.to_owned());
        } else if let Some(value) = entry.strip_prefix("ledger=") {
            ledger = Some(value.to_owned());
        } else if let Some(value) = entry.strip_prefix("clause=") {
            let (clause, state) = value.split_once(':')?;
            if clause.is_empty() || state.is_empty() {
                return None;
            }
            clauses.push(SessionClauseState {
                clause: clause.to_owned(),
                state: state.to_owned(),
            });
        }
    }
    Some(SessionCheckpoint {
        publication_branch: branch?,
        continuity_ledger_digest: ledger?,
        clauses,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::program_authority::{AuthorityMember, PROGRAM_AUTHORITY_SCHEMA_VERSION};
    use contracts::RiskTier;
    use uuid::Uuid;

    fn ticket(
        member_id: &str,
        paths: &[&str],
        provides: &[&str],
        consumes: &[&str],
    ) -> ProgramFeatureTicket {
        ProgramFeatureTicket {
            member_id: member_id.to_owned(),
            ticket: FeatureTicket {
                deliverable_paths: paths.iter().map(|path| (*path).to_owned()).collect(),
                provides: provides.iter().map(|seam| (*seam).to_owned()).collect(),
                consumes: consumes.iter().map(|seam| (*seam).to_owned()).collect(),
                bar_intents: vec!["the feature works end to end".to_owned()],
            },
        }
    }

    fn edge(from: &str, to: &str) -> DagEdge {
        DagEdge {
            from: from.to_owned(),
            to: to.to_owned(),
        }
    }

    fn authority(budgets: &[(&str, f64)]) -> ProgramAuthority {
        ProgramAuthority {
            schema_version: PROGRAM_AUTHORITY_SCHEMA_VERSION.to_owned(),
            program_id: Uuid::nil(),
            gate: "dag".to_owned(),
            approver: "operator/tester".to_owned(),
            approval_id: "approval-row".to_owned(),
            approved_digest:
                "sha256:0000000000000000000000000000000000000000000000000000000000000000".to_owned(),
            members: budgets
                .iter()
                .map(|(id, budget)| AuthorityMember {
                    id: (*id).to_owned(),
                    path: format!("tickets/{id}.md"),
                    title: format!("Member {id}"),
                    risk_tier: RiskTier::T0,
                    budget_usd: *budget,
                })
                .collect(),
        }
    }

    /// AC1 (accept half): a consistent ticket set — every consumed seam
    /// provided by a dependency ancestor, no path overlap — passes.
    #[test]
    fn consistent_ticket_set_passes_the_seam_check() {
        let tickets = vec![
            ticket(
                "FEAT-01",
                &["crates/app/src/auth/**"],
                &["auth-api: the login/session surface"],
                &["none: standalone"],
            ),
            ticket(
                "FEAT-02",
                &["crates/app/src/profile/**"],
                &["profile-view: the profile page"],
                &["auth-api: needs a logged-in session"],
            ),
        ];
        let edges = vec![edge("FEAT-02", "FEAT-01")];
        assert_eq!(check_program_seams(&tickets, &edges), Ok(()));
    }

    /// AC1 (refuse half): a consumed seam no ticket provides is refused
    /// fail-closed and the refusal names the seam and the consumer.
    #[test]
    fn unprovided_consumed_seam_is_refused_and_named() {
        let tickets = vec![
            ticket(
                "FEAT-01",
                &["crates/app/src/auth/**"],
                &["auth-api: the login surface"],
                &["none: standalone"],
            ),
            ticket(
                "FEAT-02",
                &["crates/app/src/profile/**"],
                &["profile-view: the profile page"],
                &["billing-api: needs invoices"],
            ),
        ];
        let conflict = check_program_seams(&tickets, &[edge("FEAT-02", "FEAT-01")])
            .expect_err("unprovided seam refuses");
        assert_eq!(
            conflict,
            SeamConflict::UnprovidedSeam {
                consumer: "FEAT-02".to_owned(),
                seam: "billing-api".to_owned(),
            }
        );
        let text = conflict.to_string();
        assert!(text.contains("billing-api"), "{text}");
        assert!(text.contains("FEAT-02"), "{text}");
    }

    /// A provider that exists but is not a dependency ancestor is the
    /// amend-edge case: the refusal names the discovered edge, and
    /// recording that edge heals the check without replanning.
    #[test]
    fn missing_seam_edge_is_named_and_healed_by_an_amendment() {
        let tickets = vec![
            ticket(
                "FEAT-01",
                &["crates/app/src/auth/**"],
                &["auth-api: the login surface"],
                &["none: standalone"],
            ),
            ticket(
                "FEAT-02",
                &["crates/app/src/profile/**"],
                &["profile-view: the profile page"],
                &["auth-api: needs a logged-in session"],
            ),
        ];
        let conflict = check_program_seams(&tickets, &[]).expect_err("missing edge refuses");
        assert_eq!(
            conflict,
            SeamConflict::MissingSeamEdge {
                consumer: "FEAT-02".to_owned(),
                provider: "FEAT-01".to_owned(),
                seam: "auth-api".to_owned(),
            }
        );
        assert!(conflict.to_string().contains("amend-edge"));
        let amended = apply_edge_amendments(
            Vec::new(),
            [EdgeAmendment {
                action: EdgeAmendmentAction::Add,
                from: "FEAT-02".to_owned(),
                to: "FEAT-01".to_owned(),
            }],
        );
        assert_eq!(check_program_seams(&tickets, &amended), Ok(()));
    }

    /// Deliverable-path overlaps between distinct features surface as a
    /// planning conflict naming both features and both paths.
    #[test]
    fn deliverable_path_overlap_is_a_named_planning_conflict() {
        let tickets = vec![
            ticket(
                "FEAT-01",
                &["crates/app/src/auth/**"],
                &["auth-api: the login surface"],
                &["none: standalone"],
            ),
            ticket(
                "FEAT-02",
                &["crates/app/src/auth/session.rs"],
                &["session-view: session detail"],
                &["none: standalone"],
            ),
        ];
        let conflict = check_program_seams(&tickets, &[]).expect_err("overlap refuses");
        assert_eq!(
            conflict,
            SeamConflict::DeliverablePathOverlap {
                first: "FEAT-01".to_owned(),
                first_path: "crates/app/src/auth/**".to_owned(),
                second: "FEAT-02".to_owned(),
                second_path: "crates/app/src/auth/session.rs".to_owned(),
            }
        );
        let text = conflict.to_string();
        assert!(
            text.contains("FEAT-01") && text.contains("FEAT-02"),
            "{text}"
        );
    }

    #[test]
    fn path_overlap_is_glob_aware_and_literal_prefixes_do_not_overlap() {
        assert!(paths_overlap("crates/a/src/x.rs", "crates/a/src/x.rs"));
        assert!(paths_overlap("crates/a/src/**", "crates/a/src/deep/y.rs"));
        assert!(paths_overlap("crates/a/*.rs", "crates/a/main.rs"));
        assert!(paths_overlap("crates/*/src/**", "crates/b/src/lib.rs"));
        assert!(!paths_overlap("crates/a/src/x.rs", "crates/a/src/y.rs"));
        assert!(!paths_overlap("crates/a/src", "crates/a/src/x.rs"));
        assert!(!paths_overlap("crates/a/**", "crates/b/**"));
    }

    /// One session per feature ticket; the sub-envelope is the ratified
    /// allocation when named, $75 otherwise.
    #[test]
    fn one_session_per_feature_ticket_with_default_sub_envelope() {
        let tickets = vec![
            ticket("FEAT-01", &["crates/a/src/**"], &["a: a"], &["none: n"]),
            ticket("FEAT-02", &["crates/b/src/**"], &["b: b"], &["none: n"]),
        ];
        let authority = authority(&[("FEAT-01", 90.0), ("FEAT-02", 0.0)]);
        let sessions = plan_feature_sessions(&authority, &tickets);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].member_id, "FEAT-01");
        assert!((sessions[0].sub_envelope_usd - 90.0).abs() < f64::EPSILON);
        assert_eq!(sessions[1].member_id, "FEAT-02");
        assert!(
            (sessions[1].sub_envelope_usd - SESSION_SUB_ENVELOPE_DEFAULT_USD).abs() < f64::EPSILON
        );
    }

    /// AC2 (grant half): within the ceiling the raise is granted — no park.
    #[test]
    fn raise_within_the_ceiling_grants_without_parking() {
        let decision = derive_session_grant(75.0, 25.0, 60.0, 200.0);
        assert_eq!(
            decision,
            SessionGrantDecision::Grant {
                new_sub_envelope_usd: 100.0
            }
        );
    }

    /// AC2 (park half): a raise the ceiling cannot cover parks; so do
    /// non-positive and non-finite raises.
    #[test]
    fn raise_at_the_ceiling_parks() {
        assert!(matches!(
            derive_session_grant(75.0, 25.0, 180.0, 200.0),
            SessionGrantDecision::ParkAtCeiling { .. }
        ));
        assert!(matches!(
            derive_session_grant(75.0, 0.0, 0.0, 200.0),
            SessionGrantDecision::ParkAtCeiling { .. }
        ));
        assert!(matches!(
            derive_session_grant(75.0, f64::NAN, 0.0, 200.0),
            SessionGrantDecision::ParkAtCeiling { .. }
        ));
    }

    #[test]
    fn session_grant_measure_round_trips() {
        let measure = session_grant_measure("FEAT-02", 25.0, 100.0);
        assert_eq!(
            measure,
            "program-dispatch session-grant FEAT-02 raise=25.00 envelope=100.00"
        );
        let (member, raise, envelope) = parse_session_grant_measure(&measure).expect("round trip");
        assert_eq!(member, "FEAT-02");
        assert!((raise - 25.0).abs() < f64::EPSILON);
        assert!((envelope - 100.0).abs() < f64::EPSILON);
        assert_eq!(
            parse_session_grant_measure("program-dispatch session-grant"),
            None
        );
        assert_eq!(
            parse_session_grant_measure("program-dispatch session-grant X raise=a envelope=1"),
            None
        );
    }

    /// AC2 (park record): branch, ledger, and per-clause state round-trip
    /// through the checkpoint measures a ceiling park record carries.
    #[test]
    fn session_checkpoint_round_trips_branch_ledger_and_clauses() {
        let checkpoint = SessionCheckpoint {
            publication_branch: "mambo/FEAT-02/take-1".to_owned(),
            continuity_ledger_digest: "sha256:abc123".to_owned(),
            clauses: vec![
                SessionClauseState {
                    clause: "login-works".to_owned(),
                    state: "met".to_owned(),
                },
                SessionClauseState {
                    clause: "profile-renders".to_owned(),
                    state: "unmet".to_owned(),
                },
            ],
        };
        let measures = session_checkpoint_measures("FEAT-02", &checkpoint).expect("encodes");
        assert_eq!(measures.len(), 4);
        let parsed = parse_session_checkpoint("FEAT-02", &measures).expect("round trip");
        assert_eq!(parsed, checkpoint);
        // Another member's measures are invisible to this member's parse.
        assert_eq!(parse_session_checkpoint("FEAT-01", &measures), None);
        // A checkpoint that cannot round-trip (spaces) refuses to encode.
        let unencodable = SessionCheckpoint {
            publication_branch: "has space".to_owned(),
            ..checkpoint
        };
        assert!(session_checkpoint_measures("FEAT-02", &unencodable).is_err());
    }

    /// AC3: the amend-edge measure round-trips, and recorded amendments
    /// fold over the ratified edges (add idempotent, remove exact).
    #[test]
    fn amend_edge_measure_round_trips_and_folds() {
        let add = EdgeAmendment {
            action: EdgeAmendmentAction::Add,
            from: "FEAT-02".to_owned(),
            to: "FEAT-01".to_owned(),
        };
        let measure = add.measure();
        assert_eq!(measure, "program-dispatch amend-edge add FEAT-02 FEAT-01");
        assert_eq!(EdgeAmendment::parse(&measure), Some(add.clone()));
        assert_eq!(
            EdgeAmendment::parse("program-dispatch amend-edge bogus a b"),
            None
        );
        assert_eq!(
            EdgeAmendment::parse("program-dispatch amend-edge add a"),
            None
        );

        let remove = EdgeAmendment {
            action: EdgeAmendmentAction::Remove,
            from: "FEAT-02".to_owned(),
            to: "FEAT-01".to_owned(),
        };
        assert_eq!(
            EdgeAmendment::parse(&remove.measure()),
            Some(remove.clone())
        );

        let edges = apply_edge_amendments(Vec::new(), [add.clone(), add.clone()]);
        assert_eq!(edges, vec![edge("FEAT-02", "FEAT-01")], "add is idempotent");
        let edges = apply_edge_amendments(edges, [remove]);
        assert!(edges.is_empty(), "remove deletes the exact edge");
    }
}
