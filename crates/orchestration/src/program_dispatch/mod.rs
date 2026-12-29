//! Dependency-aware program dispatch (SALSA-3-37, ADR-0012 §Decision
//! items 6–7, gap ledger row #53): the driver that walks a ratified ticket
//! DAG to completion so the operator never hand-runs the per-ticket
//! pipeline in dependency order.
//!
//! The layering mirrors plan closure (SALSA-3-24): [`derive`] is a pure,
//! stateless sequencer over immutable durable facts — no cursor, no
//! mutable progression state, no IO — and [`facts`] is the adapter that
//! assembles those facts from the evidence chain, the ratified authority
//! record, the DAG manifest, the per-member chains, the publication
//! ledger, and the attribution ledger. [`driver`] performs exactly one
//! derived action and narrates it on the program chain.
//!
//! Readiness is an evidence-only property: a member is ready iff every
//! dependency edge points at a ticket whose own chains show a completed,
//! published, and MERGED pipeline. Nothing is derived from workflow state,
//! so a crashed and restarted dispatch workflow re-derives an identical
//! queue from the same records.
//!
//! Serial dispatch is an invariant, not a knob (phase-3 README's accepted
//! concurrency limitation): at most one member execution is in flight, and
//! two live lineages are a fail-closed refusal rather than a tolerated
//! race.

pub mod board;
pub mod driver;
pub mod facts;
pub mod feature_sessions;

use std::collections::{BTreeMap, BTreeSet};

use contracts::{RiskTier, program_dag::DagEdge};
use uuid::Uuid;

use crate::execution::closure::EscalationDisposition;
use crate::program_authority::{
    PlanApprovalResolution, ProgramAuthority, resolve_member_plan_approval,
};
use feature_sessions::{
    ProgramFeatureTicket, SESSION_SUB_ENVELOPE_DEFAULT_USD, SeamConflict, SessionCheckpoint,
    check_program_seams,
};

/// Declared version of the program-dispatch vocabulary.
pub const PROGRAM_DISPATCH_VERSION: &str = "program-dispatch.v1";

/// Measure prefix of a member-lineage narration on the program chain:
/// `program-dispatch lineage <member-id> <attempt> <planning-request-id>`.
/// The narration is written BEFORE the member's plan is submitted, so a
/// crash between narration and submission re-derives the same identity.
pub const LINEAGE_MEASURE_PREFIX: &str = "program-dispatch lineage ";

/// Measure prefix of an operator pause/resume control record:
/// `program-dispatch control pause|resume`.
pub const CONTROL_MEASURE_PREFIX: &str = "program-dispatch control ";

/// Measure prefix of a program park narration:
/// `program-dispatch parked <code> <subject>`.
pub const PARK_MEASURE_PREFIX: &str = "program-dispatch parked ";

/// The gate a parked program escalates under, so a parked program lands in
/// the existing escalation queue without new machinery.
pub const PROGRAM_DISPATCH_GATE: &str = "program-dispatch";

/// Bounded member retry (ticket §2.4): one original lineage plus one
/// post-disposition re-plan. Exhaustion parks the program.
pub const MAX_MEMBER_ATTEMPTS: u32 = 2;

/// The durable state of one member lineage, derived from that member's own
/// planning, execution, publication, and merge records — never from
/// program-workflow state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberLineageState {
    /// The member's per-ticket pipeline is live: planning, awaiting an
    /// auto-resolvable approval, executing, publishing, or merging.
    Running,
    /// Parked awaiting a FRESH human plan approval. T2+ members never
    /// resolve their plan approval from the program authority
    /// (ADR-0012 autonomy bound).
    AwaitingHumanApproval,
    /// The member escalated, with its accountable disposition state. Only
    /// a REJECTED disposition makes the lineage retryable; unresolved and
    /// accepted escalations park the member as-is.
    Escalated {
        gate: String,
        disposition: EscalationDisposition,
    },
    /// Every member commit of this lineage is MERGED per the evidence
    /// chain (publication and merge records).
    Merged,
}

/// One member lineage: a program-chain narration plus the state derived
/// from the member's own chains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberLineage {
    pub member_id: String,
    /// Zero-based attempt ordinal. A post-disposition retry is a FRESH
    /// lineage at the next ordinal; the parked lineage is left terminal.
    pub attempt: u32,
    pub planning_request_id: Uuid,
    pub state: MemberLineageState,
}

/// Every durable fact the sequencer consumes.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramDispatchFacts {
    pub program_id: Uuid,
    /// The ratified program-authority record: the members, their tiers and
    /// budget allocations, and the Gate D approver the T0/T1 plan
    /// approvals are accountable to.
    pub authority: ProgramAuthority,
    /// Dependency edges from the ratified DAG manifest (`from` depends on
    /// `to`).
    pub edges: Vec<DagEdge>,
    /// Member lineages narrated on the program chain, with their derived
    /// member-chain state.
    pub lineages: Vec<MemberLineage>,
    /// The epic envelope from the program request.
    pub envelope_budget_usd: f64,
    /// Cumulative member spend attributed to this program.
    pub spent_usd: f64,
    /// Whether the newest control record paused the program.
    pub paused: bool,
    /// Operator retry grants, member id → extra attempts. Each REJECTED
    /// disposition resolving a retry-exhausted park on the program chain
    /// buys the named member exactly one more attempt: the retry stays
    /// bounded, but by recorded human decisions instead of only the
    /// hardcoded ceiling (ticket §2.4 — the bound is the invariant, not
    /// the constant).
    pub retry_grants: BTreeMap<String, u32>,
    /// Operator budget grants, member id → grant count. Each REJECTED
    /// disposition resolving a budget-envelope park on the program chain
    /// extends the epic envelope by exactly the named member's ratified
    /// budget allocation: the envelope stays bounded, but by recorded
    /// human decisions instead of only the intake constant (the same
    /// §2.4 principle — the bound is the invariant, not the constant).
    pub budget_grants: BTreeMap<String, u32>,
    /// The program's ratified feature tickets (execution v2, MAMBO-V2-05),
    /// one per member, read off the ratified decomposition. Empty for a
    /// pre-v2 program whose members are not feature-shaped; the seam check
    /// is then vacuous.
    pub feature_tickets: Vec<ProgramFeatureTicket>,
    /// Engine-native session sub-envelope raises (ADR-0015 R2), member id
    /// → total granted raise in USD, read off the chain's recorded
    /// `session-grant` measures.
    pub session_grants: BTreeMap<String, f64>,
    /// Declared `Deliverable paths:` per member parsed from the ratified
    /// decomposition tree (populates `program-dag.v0` programs whose
    /// tickets do not carry v2 `feature_tickets` sections, enabling safe
    /// disjoint-path bounded concurrency).
    pub member_deliverables: BTreeMap<String, Vec<String>>,
}

impl ProgramDispatchFacts {
    /// The envelope extension purchased by recorded operator budget
    /// grants: each grant adds the named member's ratified allocation.
    #[must_use]
    pub fn granted_budget_usd(&self) -> f64 {
        self.budget_grants
            .iter()
            .map(|(member_id, grants)| {
                self.authority
                    .members
                    .iter()
                    .find(|member| &member.id == member_id)
                    .map_or(0.0, |member| f64::from(*grants) * member.budget_usd)
            })
            .sum()
    }

    /// The intake envelope plus every recorded operator budget grant —
    /// the bound every dispatch is actually checked against. This is also
    /// the program-ratified ceiling the ADR-0015 R2 grant lane grants
    /// session sub-envelope raises within.
    #[must_use]
    pub fn effective_envelope_usd(&self) -> f64 {
        self.envelope_budget_usd + self.granted_budget_usd()
    }

    /// One member's current session sub-envelope: the ratified allocation
    /// (or the $75 default when the ratification names none) plus every
    /// engine-granted raise recorded on the chain (ADR-0015 R2).
    #[must_use]
    pub fn session_sub_envelope_usd(&self, member_id: &str) -> f64 {
        let ratified = self
            .authority
            .members
            .iter()
            .find(|member| member.id == member_id)
            .map(|member| member.budget_usd)
            .filter(|budget| *budget > 0.0)
            .unwrap_or(SESSION_SUB_ENVELOPE_DEFAULT_USD);
        ratified + self.session_grants.get(member_id).copied().unwrap_or(0.0)
    }
}

/// Why the program parked. Every variant names the operator-actionable
/// subject and the members held behind it.
#[derive(Debug, Clone, PartialEq)]
pub enum ParkReason {
    /// A member escalated; it and its transitive dependents are held.
    MemberEscalated {
        member_id: String,
        planning_request_id: Uuid,
        gate: String,
        disposition: EscalationDisposition,
        blocked: Vec<String>,
    },
    /// A T2+ member awaits a fresh human plan approval.
    AwaitingHumanApproval {
        member_id: String,
        planning_request_id: Uuid,
        blocked: Vec<String>,
    },
    /// The member's bounded retry budget is spent.
    RetryExhausted {
        member_id: String,
        attempts: u32,
        blocked: Vec<String>,
    },
    /// The next dispatch would exceed the epic envelope. Never truncated
    /// silently.
    BudgetEnvelope {
        member_id: String,
        member_budget_usd: f64,
        spent_usd: f64,
        envelope_budget_usd: f64,
    },
    /// A feature session hit the program-ratified grant ceiling (ADR-0015
    /// R2): the session checkpointed and parks with its publication
    /// branch, continuity ledger, and per-clause state preserved on the
    /// park record. Work is never vaporized.
    SessionCeiling {
        member_id: String,
        sub_envelope_usd: f64,
        raise_usd: f64,
        spent_usd: f64,
        ceiling_usd: f64,
        checkpoint: SessionCheckpoint,
    },
}

impl ParkReason {
    /// The stable park code recorded in the park measure.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::MemberEscalated { .. } => "member-escalated",
            Self::AwaitingHumanApproval { .. } => "awaiting-human-approval",
            Self::RetryExhausted { .. } => "retry-exhausted",
            Self::BudgetEnvelope { .. } => "budget-envelope",
            Self::SessionCeiling { .. } => "session-ceiling",
        }
    }

    /// The member the park is about.
    #[must_use]
    pub fn member_id(&self) -> &str {
        match self {
            Self::MemberEscalated { member_id, .. }
            | Self::AwaitingHumanApproval { member_id, .. }
            | Self::RetryExhausted { member_id, .. }
            | Self::BudgetEnvelope { member_id, .. }
            | Self::SessionCeiling { member_id, .. } => member_id,
        }
    }

    /// The transitive dependents held behind this park (empty for a budget
    /// park, which holds the whole program).
    #[must_use]
    pub fn blocked(&self) -> &[String] {
        match self {
            Self::MemberEscalated { blocked, .. }
            | Self::AwaitingHumanApproval { blocked, .. }
            | Self::RetryExhausted { blocked, .. } => blocked,
            Self::BudgetEnvelope { .. } | Self::SessionCeiling { .. } => &[],
        }
    }

    /// The operator-facing sentence recorded as the escalation defect.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::MemberEscalated {
                member_id,
                planning_request_id,
                gate,
                disposition,
                blocked,
            } => format!(
                "member {member_id} escalated at gate {gate} (plan {planning_request_id}, \
                 disposition {}); {} dependent member(s) held: {}",
                disposition.as_str(),
                blocked.len(),
                render_list(blocked)
            ),
            Self::AwaitingHumanApproval {
                member_id,
                planning_request_id,
                blocked,
            } => format!(
                "member {member_id} awaits a fresh human plan approval (plan \
                 {planning_request_id}); the program authority grants nothing above T1; \
                 {} dependent member(s) held: {}",
                blocked.len(),
                render_list(blocked)
            ),
            Self::RetryExhausted {
                member_id,
                attempts,
                blocked,
            } => format!(
                "member {member_id} exhausted its bounded retry after {attempts} lineage(s); \
                 {} dependent member(s) held: {}",
                blocked.len(),
                render_list(blocked)
            ),
            Self::BudgetEnvelope {
                member_id,
                member_budget_usd,
                spent_usd,
                envelope_budget_usd,
            } => format!(
                "dispatching member {member_id} (${member_budget_usd:.2}) would take program \
                 spend to ${:.2} against an epic envelope of ${envelope_budget_usd:.2} \
                 (spent ${spent_usd:.2})",
                spent_usd + member_budget_usd
            ),
            Self::SessionCeiling {
                member_id,
                sub_envelope_usd,
                raise_usd,
                spent_usd,
                ceiling_usd,
                checkpoint,
            } => format!(
                "session {member_id} hit the program-ratified grant ceiling: raising its \
                 ${sub_envelope_usd:.2} sub-envelope by ${raise_usd:.2} would take program \
                 spend past ${ceiling_usd:.2} (spent ${spent_usd:.2}); the session \
                 checkpointed on branch {} with continuity ledger {} and {} recorded \
                 clause state(s) — raise and resume, split the remainder, or abandon with \
                 the publication retained",
                checkpoint.publication_branch,
                checkpoint.continuity_ledger_digest,
                checkpoint.clauses.len()
            ),
        }
    }
}

fn render_list(values: &[String]) -> String {
    if values.is_empty() {
        "(none)".to_owned()
    } else {
        values.join(", ")
    }
}

/// Exactly one derived next action for a program.
#[derive(Debug, Clone, PartialEq)]
pub enum ProgramDispatchDecision {
    /// Dispatch this member's FRESH plan lineage. `planning_request_id` is
    /// the deterministic identity every driver derives for this attempt.
    Dispatch {
        member_id: String,
        attempt: u32,
        planning_request_id: Uuid,
        member_tier: RiskTier,
        approval: PlanApprovalResolution,
    },
    /// Serial invariant: one member is in flight; nothing else may be
    /// dispatched until it concludes.
    Await {
        member_id: String,
        planning_request_id: Uuid,
    },
    /// An operator paused the program.
    Paused,
    /// The program parks with an escalation; an operator disposition is
    /// required before anything else moves.
    Park { reason: ParkReason },
    /// Every member is MERGED per the evidence chain.
    Complete,
}

/// A fail-closed refusal: the durable facts are invalid or ambiguous and
/// no action may be derived from them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramDispatchRefusal {
    /// The ratified authority enumerates no members.
    NoMembers,
    /// A lineage names a ticket the ratified authority does not enumerate.
    UnknownLineageMember { member_id: String },
    /// Two lineages exist for one member at the same attempt ordinal.
    DuplicateLineage {
        member_id: String,
        attempt: u32,
        planning_request_ids: Vec<Uuid>,
    },
    /// An edge endpoint names a ticket the authority does not enumerate.
    UnknownEdgeEndpoint { from: String, to: String },
    /// The ratified edges do not form a DAG. Ratification validates
    /// acyclicity, so this is tampering or corruption, never routine.
    CyclicDependencies { members: Vec<String> },
    /// Two member lineages are live at once — the serial invariant is
    /// already violated and no further dispatch may be derived.
    ConcurrentLineages { member_ids: Vec<String> },
    /// The program's feature tickets are mutually inconsistent (spec
    /// §3/§6, gap #114): an unprovided consumed seam, a missing seam
    /// edge, or a deliverable-path overlap. Fail-closed; the conflict is
    /// named.
    SeamConflict(SeamConflict),
    /// The authority record itself refused to resolve a member.
    Authority { detail: String },
}

impl std::fmt::Display for ProgramDispatchRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMembers => {
                formatter.write_str("the ratified program-authority record enumerates no members")
            }
            Self::UnknownLineageMember { member_id } => write!(
                formatter,
                "member lineage names {member_id}, which the ratified authority does not \
                 enumerate"
            ),
            Self::DuplicateLineage {
                member_id,
                attempt,
                planning_request_ids,
            } => write!(
                formatter,
                "member {member_id} has {} lineages at attempt {attempt}: {}",
                planning_request_ids.len(),
                planning_request_ids
                    .iter()
                    .map(Uuid::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::UnknownEdgeEndpoint { from, to } => write!(
                formatter,
                "dependency edge {from} -> {to} names a ticket the ratified authority does \
                 not enumerate"
            ),
            Self::CyclicDependencies { members } => write!(
                formatter,
                "the ratified dependency edges are cyclic across: {}",
                members.join(", ")
            ),
            Self::ConcurrentLineages { member_ids } => write!(
                formatter,
                "serial dispatch is violated: live lineages for {}",
                member_ids.join(", ")
            ),
            Self::SeamConflict(conflict) => write!(formatter, "{conflict}"),
            Self::Authority { detail } => formatter.write_str(detail),
        }
    }
}

/// The derived status of one member, from its newest lineage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberStatus {
    /// No lineage has ever been narrated for this member.
    Unstarted,
    /// A lineage is live.
    Running { planning_request_id: Uuid },
    /// A lineage parks awaiting fresh human plan approval.
    AwaitingHumanApproval { planning_request_id: Uuid },
    /// A lineage escalated and is not retryable (unresolved or accepted
    /// disposition).
    Escalated {
        planning_request_id: Uuid,
        gate: String,
        disposition: EscalationDisposition,
    },
    /// A REJECTED disposition leaves the parked lineage terminal and buys
    /// a fresh lineage at `next_attempt`.
    Retryable { next_attempt: u32 },
    /// Rejected, but the bounded retry budget is spent.
    RetryExhausted { attempts: u32 },
    /// MERGED per the evidence chain.
    Merged { planning_request_id: Uuid },
}

impl MemberStatus {
    /// Whether this status satisfies a dependency edge. Only a merged
    /// member does — readiness never reads workflow state.
    #[must_use]
    pub const fn is_merged(&self) -> bool {
        matches!(self, Self::Merged { .. })
    }

    /// Whether this status holds the member (and its dependents) until an
    /// operator acts.
    #[must_use]
    pub const fn is_parked(&self) -> bool {
        matches!(
            self,
            Self::AwaitingHumanApproval { .. }
                | Self::Escalated { .. }
                | Self::RetryExhausted { .. }
        )
    }

    /// The stable status word rendered by `mambo program show`.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Unstarted => "unstarted",
            Self::Running { .. } => "in-flight",
            Self::AwaitingHumanApproval { .. } => "awaiting-human-approval",
            Self::Escalated { .. } => "escalated",
            Self::Retryable { .. } => "retryable",
            Self::RetryExhausted { .. } => "retry-exhausted",
            Self::Merged { .. } => "merged",
        }
    }
}

/// The derived queue of a program: every member's status plus the ready
/// set, in ratified build order. The operator view and the sequencer read
/// the same derivation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramQueue {
    /// `(member id, status)` in ratified build order.
    pub statuses: Vec<(String, MemberStatus)>,
    /// Members whose dependencies are all MERGED and which are neither
    /// parked, running, nor merged, in build order.
    pub ready: Vec<String>,
    /// Members held because a transitive dependency is not merged.
    pub blocked: Vec<String>,
}

impl ProgramQueue {
    /// The status of one member, if the program enumerates it.
    #[must_use]
    pub fn status(&self, member_id: &str) -> Option<&MemberStatus> {
        self.statuses
            .iter()
            .find(|(id, _)| id == member_id)
            .map(|(_, status)| status)
    }

    /// Every in-flight member and its live planning request id, in
    /// ratified build order. Bounded concurrency may keep several lanes
    /// running at once; the serial limit of one is just the `limit = 1`
    /// case of [`derive_queue_with_limit`].
    #[must_use]
    pub fn in_flight_lanes(&self) -> Vec<(&str, Uuid)> {
        self.statuses
            .iter()
            .filter_map(|(id, status)| match status {
                MemberStatus::Running {
                    planning_request_id,
                } => Some((id.as_str(), *planning_request_id)),
                _ => None,
            })
            .collect()
    }

    /// Parked members with their reason words, in build order.
    #[must_use]
    pub fn parked(&self) -> Vec<(&str, &MemberStatus)> {
        self.statuses
            .iter()
            .filter(|(_, status)| status.is_parked())
            .map(|(id, status)| (id.as_str(), status))
            .collect()
    }
}

/// Derives every member's status and the ready set from durable facts.
/// Pure: identical facts always derive an identical queue, which is what
/// makes a crashed-and-restarted dispatch workflow resume rather than
/// restart.
pub fn derive_queue(facts: &ProgramDispatchFacts) -> Result<ProgramQueue, ProgramDispatchRefusal> {
    derive_queue_with_limit(facts, 1)
}

/// Queue derivation allowing up to `max_in_flight` concurrent running members
/// (bounded DAG parallelism; `max_in_flight == 1` preserves the strict serial
/// invariant of [`derive_queue`]).
pub fn derive_queue_with_limit(
    facts: &ProgramDispatchFacts,
    max_in_flight: usize,
) -> Result<ProgramQueue, ProgramDispatchRefusal> {
    let max_in_flight = max_in_flight.max(1);
    if facts.authority.members.is_empty() {
        return Err(ProgramDispatchRefusal::NoMembers);
    }
    let ids: BTreeSet<&str> = facts
        .authority
        .members
        .iter()
        .map(|member| member.id.as_str())
        .collect();
    for lineage in &facts.lineages {
        if !ids.contains(lineage.member_id.as_str()) {
            return Err(ProgramDispatchRefusal::UnknownLineageMember {
                member_id: lineage.member_id.clone(),
            });
        }
    }
    for edge in &facts.edges {
        if !ids.contains(edge.from.as_str()) || !ids.contains(edge.to.as_str()) {
            return Err(ProgramDispatchRefusal::UnknownEdgeEndpoint {
                from: edge.from.clone(),
                to: edge.to.clone(),
            });
        }
    }

    let mut statuses: Vec<(String, MemberStatus)> =
        Vec::with_capacity(facts.authority.members.len());
    for member in &facts.authority.members {
        statuses.push((member.id.clone(), member_status(facts, &member.id)?));
    }

    let live: Vec<String> = statuses
        .iter()
        .filter(|(_, status)| matches!(status, MemberStatus::Running { .. }))
        .map(|(id, _)| id.clone())
        .collect();
    if live.len() > max_in_flight {
        return Err(ProgramDispatchRefusal::ConcurrentLineages { member_ids: live });
    }

    let dependencies = dependency_map(facts)?;
    let status_by_id: BTreeMap<&str, &MemberStatus> = statuses
        .iter()
        .map(|(id, status)| (id.as_str(), status))
        .collect();

    let mut ready = Vec::new();
    let mut blocked = Vec::new();
    for (id, status) in &statuses {
        if status.is_merged()
            || status.is_parked()
            || matches!(status, MemberStatus::Running { .. })
        {
            continue;
        }
        let satisfied = dependencies
            .get(id.as_str())
            .is_none_or(|deps| deps.iter().all(|dep| status_by_id[dep].is_merged()));
        if satisfied {
            ready.push(id.clone());
        } else {
            blocked.push(id.clone());
        }
    }

    Ok(ProgramQueue {
        statuses,
        ready,
        blocked,
    })
}

fn normalize_deliverable_path(path: &str) -> &str {
    let mut s = path.trim().trim_start_matches("./");
    loop {
        if let Some(stripped) = s.strip_suffix("/**") {
            s = stripped;
        } else if let Some(stripped) = s.strip_suffix("/*") {
            s = stripped;
        } else if let Some(stripped) = s.strip_suffix('/') {
            s = stripped;
        } else {
            break;
        }
    }
    s
}

fn deliverable_paths_overlap(a: &str, b: &str) -> bool {
    let a = normalize_deliverable_path(a);
    let b = normalize_deliverable_path(b);
    if a.is_empty() || b.is_empty() {
        return true;
    }
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

fn member_deliverable_paths<'a>(
    facts: &'a ProgramDispatchFacts,
    member_id: &str,
) -> Option<&'a [String]> {
    if let Some(ft) = facts
        .feature_tickets
        .iter()
        .find(|ft| ft.member_id == member_id)
        && !ft.ticket.deliverable_paths.is_empty()
    {
        return Some(&ft.ticket.deliverable_paths);
    }
    facts
        .member_deliverables
        .get(member_id)
        .filter(|paths| !paths.is_empty())
        .map(Vec::as_slice)
}

/// Fail-closed disjointness predicate for bounded parallel DAG dispatch:
/// returns `true` only when both `candidate_id` and every `live_id` carry
/// non-empty declared deliverable paths with zero path equality or directory
/// prefix overlap.
fn deliverables_disjoint(
    facts: &ProgramDispatchFacts,
    candidate_id: &str,
    live_ids: &[&str],
) -> bool {
    let Some(candidate_paths) = member_deliverable_paths(facts, candidate_id) else {
        return false;
    };
    for live_id in live_ids {
        let Some(live_paths) = member_deliverable_paths(facts, live_id) else {
            return false;
        };
        for cp in candidate_paths {
            for lp in live_paths {
                if deliverable_paths_overlap(cp, lp) {
                    return false;
                }
            }
        }
    }
    true
}

/// Derives exactly ONE next action for a program (ticket §2). Evaluation
/// order encodes the ticket's own precedence: a recorded operator pause
/// first, then the serial invariant, then completion, then the ready set
/// (budget-checked), then containment of whatever holds the remainder.
pub fn derive(
    facts: &ProgramDispatchFacts,
) -> Result<ProgramDispatchDecision, ProgramDispatchRefusal> {
    derive_with_concurrency(facts, 1)
}

/// Bounded-concurrency derivation: allows up to `max_in_flight` members to
/// run concurrently when their DAG dependencies are merged and their
/// declared deliverable paths are strictly disjoint. Budget reservation
/// sums all currently in-flight members alongside the candidate; if a
/// secondary parallel dispatch would exceed the envelope while another
/// member is still in flight, it awaits instead of falsely parking.
pub fn derive_with_concurrency(
    facts: &ProgramDispatchFacts,
    max_in_flight: usize,
) -> Result<ProgramDispatchDecision, ProgramDispatchRefusal> {
    let max_in_flight = max_in_flight.max(1);
    let queue = derive_queue_with_limit(facts, max_in_flight)?;

    // Seam checks before any dispatch (MAMBO-V2-05, spec §3/§6): a
    // mutually inconsistent feature-ticket set refuses fail-closed with
    // the conflict named, BEFORE any build spend.
    check_program_seams(&facts.feature_tickets, &facts.edges)
        .map_err(ProgramDispatchRefusal::SeamConflict)?;

    if facts.paused {
        return Ok(ProgramDispatchDecision::Paused);
    }

    let live: Vec<(&str, Uuid)> = queue
        .statuses
        .iter()
        .filter_map(|(id, status)| match status {
            MemberStatus::Running {
                planning_request_id,
            } => Some((id.as_str(), *planning_request_id)),
            _ => None,
        })
        .collect();

    if live.len() >= max_in_flight {
        let (member_id, planning_request_id) = live[0];
        return Ok(ProgramDispatchDecision::Await {
            member_id: member_id.to_owned(),
            planning_request_id,
        });
    }
    if live.is_empty() && queue.statuses.iter().all(|(_, status)| status.is_merged()) {
        return Ok(ProgramDispatchDecision::Complete);
    }

    let live_ids: Vec<&str> = live.iter().map(|(id, _)| *id).collect();
    let in_flight_reserved_usd: f64 = live_ids
        .iter()
        .filter_map(|id| facts.authority.members.iter().find(|m| m.id == *id))
        .map(|m| m.budget_usd)
        .sum();
    let effective_envelope_usd = facts.effective_envelope_usd();

    let candidate_id = queue
        .ready
        .iter()
        .find(|id| live_ids.is_empty() || deliverables_disjoint(facts, id, &live_ids));

    if let Some(member_id) = candidate_id {
        let member = facts
            .authority
            .members
            .iter()
            .find(|member| &member.id == member_id)
            .expect("ready members come from the authority roster");
        // Ticket §2.5: the envelope is checked BEFORE every dispatch, so a
        // would-exceed dispatch parks the program instead of truncating.
        // The bound is the intake envelope plus every recorded operator
        // budget grant (a rejected disposition on a budget-envelope park).
        if facts.spent_usd + in_flight_reserved_usd + member.budget_usd > effective_envelope_usd {
            if !live.is_empty() {
                let (running_id, planning_request_id) = live[0];
                return Ok(ProgramDispatchDecision::Await {
                    member_id: running_id.to_owned(),
                    planning_request_id,
                });
            }
            return Ok(ProgramDispatchDecision::Park {
                reason: ParkReason::BudgetEnvelope {
                    member_id: member_id.clone(),
                    member_budget_usd: member.budget_usd,
                    spent_usd: facts.spent_usd,
                    envelope_budget_usd: effective_envelope_usd,
                },
            });
        }
        let attempt = match queue.status(member_id) {
            Some(MemberStatus::Retryable { next_attempt }) => *next_attempt,
            _ => 0,
        };
        let approval = resolve_member_plan_approval(&facts.authority, member_id)
            .map_err(|detail| ProgramDispatchRefusal::Authority { detail })?;
        return Ok(ProgramDispatchDecision::Dispatch {
            member_id: member_id.clone(),
            attempt,
            planning_request_id: derive_member_planning_request_id(
                facts.program_id,
                member_id,
                attempt,
            ),
            member_tier: member.risk_tier,
            approval,
        });
    }

    if let Some((member_id, planning_request_id)) = live.first().copied() {
        return Ok(ProgramDispatchDecision::Await {
            member_id: member_id.to_owned(),
            planning_request_id,
        });
    }

    // Nothing ready, nothing in flight, not complete: some member parks the
    // remainder. Name the FIRST parked member in build order and the
    // transitive dependents it holds.
    let dependents = transitive_dependents(facts, &queue);
    for (member_id, status) in &queue.statuses {
        let blocked = dependents
            .get(member_id.as_str())
            .cloned()
            .unwrap_or_default();
        let reason = match status {
            MemberStatus::AwaitingHumanApproval {
                planning_request_id,
            } => ParkReason::AwaitingHumanApproval {
                member_id: member_id.clone(),
                planning_request_id: *planning_request_id,
                blocked,
            },
            MemberStatus::Escalated {
                planning_request_id,
                gate,
                disposition,
            } => ParkReason::MemberEscalated {
                member_id: member_id.clone(),
                planning_request_id: *planning_request_id,
                gate: gate.clone(),
                disposition: *disposition,
                blocked,
            },
            MemberStatus::RetryExhausted { attempts } => ParkReason::RetryExhausted {
                member_id: member_id.clone(),
                attempts: *attempts,
                blocked,
            },
            _ => continue,
        };
        return Ok(ProgramDispatchDecision::Park { reason });
    }

    // Every remaining member is blocked by an unmerged dependency while no
    // member is parked, running, or ready: the facts cannot happen under an
    // acyclic graph, so treat it as a cycle rather than inventing an action.
    Err(ProgramDispatchRefusal::CyclicDependencies {
        members: queue.blocked,
    })
}

/// The newest lineage of a member decides its status; earlier attempts are
/// terminal history.
fn member_status(
    facts: &ProgramDispatchFacts,
    member_id: &str,
) -> Result<MemberStatus, ProgramDispatchRefusal> {
    let mut lineages: Vec<&MemberLineage> = facts
        .lineages
        .iter()
        .filter(|lineage| lineage.member_id == member_id)
        .collect();
    if lineages.is_empty() {
        return Ok(MemberStatus::Unstarted);
    }
    lineages.sort_by_key(|lineage| lineage.attempt);
    let newest_attempt = lineages
        .last()
        .expect("non-empty lineage list has a last entry")
        .attempt;
    let newest: Vec<&MemberLineage> = lineages
        .iter()
        .copied()
        .filter(|lineage| lineage.attempt == newest_attempt)
        .collect();
    if newest.len() > 1 {
        return Err(ProgramDispatchRefusal::DuplicateLineage {
            member_id: member_id.to_owned(),
            attempt: newest_attempt,
            planning_request_ids: newest
                .iter()
                .map(|lineage| lineage.planning_request_id)
                .collect(),
        });
    }
    let lineage = newest[0];
    Ok(match &lineage.state {
        MemberLineageState::Running => MemberStatus::Running {
            planning_request_id: lineage.planning_request_id,
        },
        MemberLineageState::AwaitingHumanApproval => MemberStatus::AwaitingHumanApproval {
            planning_request_id: lineage.planning_request_id,
        },
        MemberLineageState::Merged => MemberStatus::Merged {
            planning_request_id: lineage.planning_request_id,
        },
        MemberLineageState::Escalated { gate, disposition } => match disposition {
            // Ticket §2.4: the operated retry protocol is a FRESH plan
            // lineage; the resolved lineage is left terminal. A
            // disposition on a product-clarification bounce arms the
            // retry whichever way it was decided — the document answers
            // the bounce's questions and no resume flavor serves the
            // product front door, so an accepted bounce held here would
            // park the member forever.
            EscalationDisposition::Rejected => retryable_member(facts, member_id, lineage),
            EscalationDisposition::Accepted
                if gate == crate::workflow::PRODUCT_CLARIFICATION_GATE =>
            {
                retryable_member(facts, member_id, lineage)
            }
            EscalationDisposition::Unresolved | EscalationDisposition::Accepted => {
                MemberStatus::Escalated {
                    planning_request_id: lineage.planning_request_id,
                    gate: gate.clone(),
                    disposition: *disposition,
                }
            }
        },
    })
}

/// The retry arm of a disposed member escalation: a fresh take follows
/// unless the attempt budget (plus any operator retry grants) is spent.
fn retryable_member(
    facts: &ProgramDispatchFacts,
    member_id: &str,
    lineage: &MemberLineage,
) -> MemberStatus {
    let attempts = lineage.attempt + 1;
    let granted = facts.retry_grants.get(member_id).copied().unwrap_or(0);
    if attempts >= MAX_MEMBER_ATTEMPTS.saturating_add(granted) {
        MemberStatus::RetryExhausted { attempts }
    } else {
        MemberStatus::Retryable {
            next_attempt: attempts,
        }
    }
}

/// `member -> its direct dependencies`, with acyclicity enforced.
fn dependency_map(
    facts: &ProgramDispatchFacts,
) -> Result<BTreeMap<&str, Vec<&str>>, ProgramDispatchRefusal> {
    let mut dependencies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &facts.edges {
        if edge.from == edge.to {
            return Err(ProgramDispatchRefusal::CyclicDependencies {
                members: vec![edge.from.clone()],
            });
        }
        dependencies
            .entry(edge.from.as_str())
            .or_default()
            .push(edge.to.as_str());
    }
    assert_acyclic(facts, &dependencies)?;
    Ok(dependencies)
}

/// Kahn's algorithm over the ratified edges. Ratification already
/// validated acyclicity (DAG004), so a cycle here means the facts were
/// corrupted between ratification and dispatch.
fn assert_acyclic(
    facts: &ProgramDispatchFacts,
    dependencies: &BTreeMap<&str, Vec<&str>>,
) -> Result<(), ProgramDispatchRefusal> {
    let mut remaining: BTreeMap<&str, usize> = facts
        .authority
        .members
        .iter()
        .map(|member| {
            (
                member.id.as_str(),
                dependencies
                    .get(member.id.as_str())
                    .map_or(0, |deps| deps.len()),
            )
        })
        .collect();
    let mut progress = true;
    while progress {
        progress = false;
        let settled: Vec<&str> = remaining
            .iter()
            .filter(|(_, degree)| **degree == 0)
            .map(|(id, _)| *id)
            .collect();
        for id in settled {
            remaining.remove(id);
            progress = true;
            for (dependent, deps) in dependencies {
                if deps.contains(&id)
                    && let Some(degree) = remaining.get_mut(dependent)
                {
                    *degree -= 1;
                }
            }
        }
    }
    if remaining.is_empty() {
        Ok(())
    } else {
        Err(ProgramDispatchRefusal::CyclicDependencies {
            members: remaining.keys().map(|id| (*id).to_owned()).collect(),
        })
    }
}

/// `member -> transitive dependents still awaiting it`, in build order.
/// Used to name exactly which members a park holds (ticket §2.4's
/// containment: independent subtrees are never listed).
fn transitive_dependents(
    facts: &ProgramDispatchFacts,
    queue: &ProgramQueue,
) -> BTreeMap<String, Vec<String>> {
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &facts.edges {
        dependents
            .entry(edge.to.as_str())
            .or_default()
            .push(edge.from.as_str());
    }
    let mut result = BTreeMap::new();
    for (member_id, _) in &queue.statuses {
        let mut held: BTreeSet<&str> = BTreeSet::new();
        let mut frontier = vec![member_id.as_str()];
        while let Some(current) = frontier.pop() {
            for dependent in dependents.get(current).into_iter().flatten() {
                if held.insert(dependent) {
                    frontier.push(dependent);
                }
            }
        }
        let ordered = queue
            .statuses
            .iter()
            .filter(|(id, status)| held.contains(id.as_str()) && !status.is_merged())
            .map(|(id, _)| id.clone())
            .collect();
        result.insert(member_id.clone(), ordered);
    }
    result
}

/// The deterministic planning request id for one member attempt: a
/// UUIDv7-shaped function of the program, the member, and the attempt
/// ordinal, so a crash between narration and submission re-derives the
/// same Restate workflow key instead of double-running the member.
#[must_use]
pub fn derive_member_planning_request_id(program_id: Uuid, member_id: &str, attempt: u32) -> Uuid {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"program-dispatch.v1:");
    hasher.update(program_id.to_string().as_bytes());
    hasher.update(b":");
    hasher.update(member_id.as_bytes());
    hasher.update(b":");
    hasher.update(attempt.to_string().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// The lineage narration measure for one member attempt.
#[must_use]
pub fn lineage_measure(member_id: &str, attempt: u32, planning_request_id: Uuid) -> String {
    format!("{LINEAGE_MEASURE_PREFIX}{member_id} {attempt} {planning_request_id}")
}

/// Parses one lineage narration measure back into its three fields.
#[must_use]
pub fn parse_lineage_measure(measure: &str) -> Option<(String, u32, Uuid)> {
    let rest = measure.strip_prefix(LINEAGE_MEASURE_PREFIX)?;
    let mut fields = rest.split(' ');
    let member_id = fields.next()?;
    let attempt = fields.next()?.parse::<u32>().ok()?;
    let planning_request_id = Uuid::parse_str(fields.next()?).ok()?;
    if fields.next().is_some() || member_id.is_empty() {
        return None;
    }
    Some((member_id.to_owned(), attempt, planning_request_id))
}

/// An operator control event on the program chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchControl {
    Pause,
    Resume,
}

impl DispatchControl {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
        }
    }

    /// The control measure recorded on the program chain.
    #[must_use]
    pub fn measure(self) -> String {
        format!("{CONTROL_MEASURE_PREFIX}{}", self.as_str())
    }

    /// Parses one control measure.
    #[must_use]
    pub fn parse(measure: &str) -> Option<Self> {
        match measure.strip_prefix(CONTROL_MEASURE_PREFIX)? {
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            _ => None,
        }
    }
}

/// The park narration measure.
#[must_use]
pub fn park_measure(reason: &ParkReason) -> String {
    format!(
        "{PARK_MEASURE_PREFIX}{} {}",
        reason.code(),
        reason.member_id()
    )
}

/// Parses one park narration measure into `(code, member id)`.
#[must_use]
pub fn parse_park_measure(measure: &str) -> Option<(String, String)> {
    let rest = measure.strip_prefix(PARK_MEASURE_PREFIX)?;
    let (code, member_id) = rest.split_once(' ')?;
    if code.is_empty() || member_id.is_empty() || member_id.contains(' ') {
        return None;
    }
    Some((code.to_owned(), member_id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::program_authority::{AuthorityMember, PROGRAM_AUTHORITY_SCHEMA_VERSION};

    const PROGRAM: &str = "01900000-0000-7000-8000-000000000337";
    const DIGEST: &str = "sha256:3737373737373737373737373737373737373737373737373737373737373737";

    fn program_id() -> Uuid {
        Uuid::parse_str(PROGRAM).expect("fixture program id")
    }

    fn plan_id(suffix: u8) -> Uuid {
        Uuid::parse_str(&format!("01900000-0000-7000-8000-0000000001{suffix:02}"))
            .expect("fixture plan id")
    }

    fn member(id: &str, tier: RiskTier, budget: f64) -> AuthorityMember {
        AuthorityMember {
            id: id.to_owned(),
            path: format!("tickets/{id}.md"),
            title: format!("Member {id}"),
            risk_tier: tier,
            budget_usd: budget,
        }
    }

    fn edge(from: &str, to: &str) -> DagEdge {
        DagEdge {
            from: from.to_owned(),
            to: to.to_owned(),
        }
    }

    /// A,B,C,D where B and C depend on A and D is independent — the
    /// ticket's own AC4 topology.
    fn facts(lineages: Vec<MemberLineage>) -> ProgramDispatchFacts {
        ProgramDispatchFacts {
            program_id: program_id(),
            authority: ProgramAuthority {
                schema_version: PROGRAM_AUTHORITY_SCHEMA_VERSION.to_owned(),
                program_id: program_id(),
                gate: "dag".to_owned(),
                approver: "operator/tester".to_owned(),
                approval_id: "approval-row".to_owned(),
                approved_digest: DIGEST.to_owned(),
                members: vec![
                    member("EPIC-01", RiskTier::T0, 2.0),
                    member("EPIC-02", RiskTier::T1, 2.0),
                    member("EPIC-03", RiskTier::T0, 2.0),
                    member("EPIC-04", RiskTier::T0, 2.0),
                ],
            },
            edges: vec![edge("EPIC-02", "EPIC-01"), edge("EPIC-03", "EPIC-01")],
            lineages,
            envelope_budget_usd: 100.0,
            spent_usd: 0.0,
            paused: false,
            retry_grants: BTreeMap::new(),
            budget_grants: BTreeMap::new(),
            feature_tickets: Vec::new(),
            session_grants: BTreeMap::new(),
            member_deliverables: BTreeMap::new(),
        }
    }

    fn lineage(member_id: &str, attempt: u32, state: MemberLineageState) -> MemberLineage {
        MemberLineage {
            member_id: member_id.to_owned(),
            attempt,
            planning_request_id: derive_member_planning_request_id(
                program_id(),
                member_id,
                attempt,
            ),
            state,
        }
    }

    fn dispatched(decision: &ProgramDispatchDecision) -> &str {
        match decision {
            ProgramDispatchDecision::Dispatch { member_id, .. } => member_id,
            other => panic!("expected a dispatch, got {other:?}"),
        }
    }

    /// AC2/AC3: the first dispatch is the first ready member in build
    /// order, and a T0 member resolves its plan approval from the ratified
    /// authority with no operator action.
    #[test]
    fn first_dispatch_is_build_order_and_t0_auto_grants() {
        let facts = facts(Vec::new());
        let decision = derive(&facts).expect("derives");
        assert_eq!(dispatched(&decision), "EPIC-01");
        let ProgramDispatchDecision::Dispatch {
            approval,
            attempt,
            planning_request_id,
            ..
        } = decision
        else {
            unreachable!("asserted above")
        };
        assert_eq!(attempt, 0);
        assert_eq!(
            planning_request_id,
            derive_member_planning_request_id(program_id(), "EPIC-01", 0)
        );
        assert!(matches!(
            approval,
            PlanApprovalResolution::AutoGranted { .. }
        ));
    }

    /// AC3: a T2 member never resolves from the authority; the program
    /// dispatches it only with a fresh human plan approval required.
    #[test]
    fn t2_member_requires_a_fresh_human_approval() {
        let mut facts = facts(Vec::new());
        facts.authority.members[0].risk_tier = RiskTier::T2;
        let ProgramDispatchDecision::Dispatch { approval, .. } = derive(&facts).expect("derives")
        else {
            panic!("expected a dispatch")
        };
        assert_eq!(
            approval,
            PlanApprovalResolution::HumanRequired {
                member_tier: RiskTier::T2
            }
        );
    }

    /// AC3 (park half): once the T2 member's lineage reports it awaiting a
    /// human, the program parks on it rather than skipping ahead.
    #[test]
    fn awaiting_human_approval_parks_the_program_with_its_dependents_named() {
        let facts = facts(vec![lineage(
            "EPIC-01",
            0,
            MemberLineageState::AwaitingHumanApproval,
        )]);
        // EPIC-04 is independent, so it dispatches first.
        assert_eq!(dispatched(&derive(&facts).expect("derives")), "EPIC-04");
        let mut facts = facts;
        facts
            .lineages
            .push(lineage("EPIC-04", 0, MemberLineageState::Merged));
        let ProgramDispatchDecision::Park { reason } = derive(&facts).expect("derives") else {
            panic!("expected a park")
        };
        assert_eq!(reason.code(), "awaiting-human-approval");
        assert_eq!(reason.member_id(), "EPIC-01");
        assert_eq!(reason.blocked(), ["EPIC-02", "EPIC-03"]);
    }

    /// AC2: a member whose dependency has no merge record is never
    /// dispatched, whatever else that dependency's chain says.
    #[test]
    fn dependents_never_dispatch_before_their_dependency_merges() {
        for state in [
            MemberLineageState::Running,
            MemberLineageState::AwaitingHumanApproval,
            MemberLineageState::Escalated {
                gate: "test".to_owned(),
                disposition: EscalationDisposition::Unresolved,
            },
        ] {
            let facts = facts(vec![lineage("EPIC-01", 0, state.clone())]);
            let queue = derive_queue(&facts).expect("derives");
            assert!(!queue.ready.contains(&"EPIC-02".to_owned()), "{state:?}");
            assert!(!queue.ready.contains(&"EPIC-03".to_owned()), "{state:?}");
            assert_eq!(queue.blocked, ["EPIC-02", "EPIC-03"], "{state:?}");
        }
        let merged = facts(vec![lineage("EPIC-01", 0, MemberLineageState::Merged)]);
        let queue = derive_queue(&merged).expect("derives");
        assert_eq!(queue.ready, ["EPIC-02", "EPIC-03", "EPIC-04"]);
        assert!(queue.blocked.is_empty());
    }

    /// AC6: a live lineage suppresses every dispatch — the serial
    /// invariant is derived, not scheduled.
    #[test]
    fn a_live_lineage_suppresses_every_other_dispatch() {
        let facts = facts(vec![lineage("EPIC-01", 0, MemberLineageState::Running)]);
        let decision = derive(&facts).expect("derives");
        assert_eq!(
            decision,
            ProgramDispatchDecision::Await {
                member_id: "EPIC-01".to_owned(),
                planning_request_id: derive_member_planning_request_id(program_id(), "EPIC-01", 0),
            }
        );
    }

    /// AC6 (fail-closed half): two live lineages are a refusal, never a
    /// tolerated race.
    #[test]
    fn two_live_lineages_refuse() {
        let facts = facts(vec![
            lineage("EPIC-01", 0, MemberLineageState::Running),
            lineage("EPIC-04", 0, MemberLineageState::Running),
        ]);
        assert_eq!(
            derive(&facts).unwrap_err(),
            ProgramDispatchRefusal::ConcurrentLineages {
                member_ids: vec!["EPIC-01".to_owned(), "EPIC-04".to_owned()],
            }
        );
    }

    /// AC4: an escalation on A parks B and C while the independent D still
    /// dispatches; a rejected disposition then buys exactly one fresh
    /// lineage and the program completes.
    #[test]
    fn escalation_contains_dependents_while_independent_subtrees_proceed() {
        let escalated = MemberLineageState::Escalated {
            gate: "test".to_owned(),
            disposition: EscalationDisposition::Unresolved,
        };
        let mut facts = facts(vec![lineage("EPIC-01", 0, escalated)]);
        assert_eq!(dispatched(&derive(&facts).expect("derives")), "EPIC-04");

        facts
            .lineages
            .push(lineage("EPIC-04", 0, MemberLineageState::Merged));
        let ProgramDispatchDecision::Park { reason } = derive(&facts).expect("derives") else {
            panic!("expected a park")
        };
        assert_eq!(reason.code(), "member-escalated");
        assert_eq!(reason.blocked(), ["EPIC-02", "EPIC-03"]);

        // The operator rejects the escalation: a FRESH lineage at the next
        // attempt, with the parked lineage left terminal.
        facts.lineages[0].state = MemberLineageState::Escalated {
            gate: "test".to_owned(),
            disposition: EscalationDisposition::Rejected,
        };
        let decision = derive(&facts).expect("derives");
        let ProgramDispatchDecision::Dispatch {
            member_id,
            attempt,
            planning_request_id,
            ..
        } = decision
        else {
            panic!("expected a dispatch")
        };
        assert_eq!(member_id, "EPIC-01");
        assert_eq!(attempt, 1);
        assert_ne!(
            planning_request_id, facts.lineages[0].planning_request_id,
            "a retry is a fresh plan lineage, never the parked one"
        );

        facts
            .lineages
            .push(lineage("EPIC-01", 1, MemberLineageState::Merged));
        assert_eq!(dispatched(&derive(&facts).expect("derives")), "EPIC-02");
        facts
            .lineages
            .push(lineage("EPIC-02", 0, MemberLineageState::Merged));
        facts
            .lineages
            .push(lineage("EPIC-03", 0, MemberLineageState::Merged));
        assert_eq!(
            derive(&facts).expect("derives"),
            ProgramDispatchDecision::Complete
        );
    }

    /// A disposition on a product-clarification bounce arms the retry
    /// whichever way it was decided: the document answers the bounce's
    /// questions and no resume flavor serves the product front door, so
    /// an accepted bounce must dispatch a fresh take, never hold the
    /// member (and its dependents) forever.
    #[test]
    fn an_accepted_product_clarification_bounce_arms_the_retry() {
        let facts = facts(vec![lineage(
            "EPIC-01",
            0,
            MemberLineageState::Escalated {
                gate: crate::workflow::PRODUCT_CLARIFICATION_GATE.to_owned(),
                disposition: EscalationDisposition::Accepted,
            },
        )]);
        let decision = derive(&facts).expect("derives");
        let ProgramDispatchDecision::Dispatch {
            member_id, attempt, ..
        } = decision
        else {
            panic!("expected a fresh dispatch, got {decision:?}")
        };
        assert_eq!(member_id, "EPIC-01");
        assert_eq!(attempt, 1);
    }

    /// The accepted-disposition hold stands everywhere else: only the
    /// product-clarification gate has the answers-arm-a-retry semantics.
    #[test]
    fn an_accepted_escalation_at_any_other_gate_still_parks() {
        let mut facts = facts(vec![lineage(
            "EPIC-01",
            0,
            MemberLineageState::Escalated {
                gate: "critique".to_owned(),
                disposition: EscalationDisposition::Accepted,
            },
        )]);
        facts
            .lineages
            .push(lineage("EPIC-04", 0, MemberLineageState::Merged));
        let ProgramDispatchDecision::Park { reason } = derive(&facts).expect("derives") else {
            panic!("expected a park")
        };
        assert_eq!(reason.code(), "member-escalated");
        assert_eq!(reason.member_id(), "EPIC-01");
    }

    /// Ticket §2.4: the per-member retry is bounded; exhaustion parks the
    /// program instead of re-planning forever.
    #[test]
    fn bounded_member_retry_parks_on_exhaustion() {
        let rejected = MemberLineageState::Escalated {
            gate: "test".to_owned(),
            disposition: EscalationDisposition::Rejected,
        };
        let facts = facts(vec![
            lineage("EPIC-01", 0, rejected.clone()),
            lineage("EPIC-01", 1, rejected),
            lineage("EPIC-04", 0, MemberLineageState::Merged),
        ]);
        let ProgramDispatchDecision::Park { reason } = derive(&facts).expect("derives") else {
            panic!("expected a park")
        };
        assert_eq!(reason.code(), "retry-exhausted");
        assert_eq!(
            reason,
            ParkReason::RetryExhausted {
                member_id: "EPIC-01".to_owned(),
                attempts: MAX_MEMBER_ATTEMPTS,
                blocked: vec!["EPIC-02".to_owned(), "EPIC-03".to_owned()],
            }
        );
    }

    /// An operator retry grant (a rejected disposition on the program's
    /// retry-exhausted park) buys the named member exactly one more
    /// attempt; the retry stays bounded by recorded human decisions.
    #[test]
    fn a_retry_grant_extends_the_member_bound_by_one_attempt() {
        let rejected = MemberLineageState::Escalated {
            gate: "test".to_owned(),
            disposition: EscalationDisposition::Rejected,
        };
        let mut facts = facts(vec![
            lineage("EPIC-01", 0, rejected.clone()),
            lineage("EPIC-01", 1, rejected),
        ]);
        facts.retry_grants.insert("EPIC-01".to_owned(), 1);
        let decision = derive(&facts).expect("derives");
        let ProgramDispatchDecision::Dispatch {
            member_id, attempt, ..
        } = decision
        else {
            panic!("expected a dispatch, got {decision:?}")
        };
        assert_eq!(member_id, "EPIC-01");
        assert_eq!(attempt, MAX_MEMBER_ATTEMPTS);
    }

    /// AC5: the envelope is checked before the dispatch, and the park
    /// names the arithmetic rather than truncating the program.
    #[test]
    fn envelope_breach_parks_before_the_offending_dispatch() {
        let mut facts = facts(Vec::new());
        facts.envelope_budget_usd = 5.0;
        facts.spent_usd = 4.0;
        let ProgramDispatchDecision::Park { reason } = derive(&facts).expect("derives") else {
            panic!("expected a park")
        };
        assert_eq!(
            reason,
            ParkReason::BudgetEnvelope {
                member_id: "EPIC-01".to_owned(),
                member_budget_usd: 2.0,
                spent_usd: 4.0,
                envelope_budget_usd: 5.0,
            }
        );
        assert!(reason.detail().contains("$6.00"), "{}", reason.detail());
        // Exactly at the envelope is permitted; only a would-exceed parks.
        facts.spent_usd = 3.0;
        assert!(matches!(
            derive(&facts).expect("derives"),
            ProgramDispatchDecision::Dispatch { .. }
        ));
    }

    /// An operator budget grant (a rejected disposition on the program's
    /// budget-envelope park) extends the envelope by exactly the named
    /// member's ratified allocation; the park reports the effective
    /// envelope so the arithmetic stays truthful.
    #[test]
    fn a_budget_grant_extends_the_envelope_by_the_member_allocation() {
        let mut facts = facts(Vec::new());
        facts.envelope_budget_usd = 5.0;
        facts.spent_usd = 4.0;
        // One grant for EPIC-01 (budget $2.00): envelope 5 + 2 = 7, so the
        // $4 + $2 dispatch fits.
        facts.budget_grants.insert("EPIC-01".to_owned(), 1);
        assert_eq!(facts.effective_envelope_usd(), 7.0);
        assert!(matches!(
            derive(&facts).expect("derives"),
            ProgramDispatchDecision::Dispatch { .. }
        ));
        // Still bounded: more spend re-parks against the effective
        // envelope, and the park names the extended figure.
        facts.spent_usd = 6.0;
        let ProgramDispatchDecision::Park { reason } = derive(&facts).expect("derives") else {
            panic!("expected a park")
        };
        assert_eq!(
            reason,
            ParkReason::BudgetEnvelope {
                member_id: "EPIC-01".to_owned(),
                member_budget_usd: 2.0,
                spent_usd: 6.0,
                envelope_budget_usd: 7.0,
            }
        );
        // A grant for an unknown member extends nothing.
        facts.budget_grants.insert("EPIC-99".to_owned(), 3);
        assert_eq!(facts.effective_envelope_usd(), 7.0);
    }

    /// Ticket §2.6: a recorded pause suppresses dispatch without losing
    /// the derived queue, and a resume restores it.
    #[test]
    fn pause_suppresses_dispatch_and_resume_restores_it() {
        let mut facts = facts(Vec::new());
        facts.paused = true;
        assert_eq!(
            derive(&facts).expect("derives"),
            ProgramDispatchDecision::Paused
        );
        assert_eq!(derive_queue(&facts).expect("derives").ready.len(), 2);
        facts.paused = false;
        assert_eq!(dispatched(&derive(&facts).expect("derives")), "EPIC-01");
    }

    /// AC2: the derivation is a pure function of the facts, so a killed
    /// and restarted workflow reaches an identical queue and decision.
    #[test]
    fn derivation_is_reproducible_from_facts_alone() {
        let facts = facts(vec![
            lineage("EPIC-01", 0, MemberLineageState::Merged),
            lineage("EPIC-02", 0, MemberLineageState::Running),
        ]);
        let first = derive(&facts).expect("derives");
        let first_queue = derive_queue(&facts).expect("derives");
        // Fact order is incidental: the same records read back in any order
        // derive the same state.
        let mut shuffled = facts.clone();
        shuffled.lineages.reverse();
        assert_eq!(derive(&shuffled).expect("derives"), first);
        assert_eq!(derive_queue(&shuffled).expect("derives"), first_queue);
    }

    /// Fail-closed inputs: unknown members, duplicate lineages at one
    /// attempt, unknown edge endpoints, and cycles never derive an action.
    #[test]
    fn invalid_facts_refuse() {
        let mut unknown = facts(Vec::new());
        unknown.lineages.push(MemberLineage {
            member_id: "EPIC-99".to_owned(),
            attempt: 0,
            planning_request_id: plan_id(9),
            state: MemberLineageState::Running,
        });
        assert_eq!(
            derive(&unknown).unwrap_err(),
            ProgramDispatchRefusal::UnknownLineageMember {
                member_id: "EPIC-99".to_owned(),
            }
        );

        let mut duplicate = facts(vec![lineage("EPIC-01", 0, MemberLineageState::Running)]);
        duplicate.lineages.push(MemberLineage {
            member_id: "EPIC-01".to_owned(),
            attempt: 0,
            planning_request_id: plan_id(1),
            state: MemberLineageState::Running,
        });
        assert!(matches!(
            derive(&duplicate).unwrap_err(),
            ProgramDispatchRefusal::DuplicateLineage { .. }
        ));

        let mut dangling = facts(Vec::new());
        dangling.edges.push(edge("EPIC-02", "EPIC-99"));
        assert_eq!(
            derive(&dangling).unwrap_err(),
            ProgramDispatchRefusal::UnknownEdgeEndpoint {
                from: "EPIC-02".to_owned(),
                to: "EPIC-99".to_owned(),
            }
        );

        let mut cyclic = facts(Vec::new());
        cyclic.edges.push(edge("EPIC-01", "EPIC-02"));
        assert!(matches!(
            derive(&cyclic).unwrap_err(),
            ProgramDispatchRefusal::CyclicDependencies { .. }
        ));

        let mut empty = facts(Vec::new());
        empty.authority.members.clear();
        assert_eq!(
            derive(&empty).unwrap_err(),
            ProgramDispatchRefusal::NoMembers
        );
    }

    /// Narration vocabulary round-trips exactly; malformed measures are
    /// never half-parsed.
    #[test]
    fn narration_measures_round_trip() {
        let id = derive_member_planning_request_id(program_id(), "EPIC-02", 1);
        let measure = lineage_measure("EPIC-02", 1, id);
        assert_eq!(
            parse_lineage_measure(&measure),
            Some(("EPIC-02".to_owned(), 1, id))
        );
        assert_eq!(
            parse_lineage_measure("program-dispatch lineage EPIC-02"),
            None
        );
        assert_eq!(
            parse_lineage_measure(&format!("program-dispatch lineage EPIC-02 x {id}")),
            None
        );
        assert_eq!(parse_lineage_measure("result-tree.v1=abc"), None);

        assert_eq!(
            DispatchControl::parse(&DispatchControl::Pause.measure()),
            Some(DispatchControl::Pause)
        );
        assert_eq!(
            DispatchControl::parse(&DispatchControl::Resume.measure()),
            Some(DispatchControl::Resume)
        );
        assert_eq!(
            DispatchControl::parse("program-dispatch control halt"),
            None
        );

        let reason = ParkReason::BudgetEnvelope {
            member_id: "EPIC-01".to_owned(),
            member_budget_usd: 2.0,
            spent_usd: 4.0,
            envelope_budget_usd: 5.0,
        };
        assert_eq!(
            parse_park_measure(&park_measure(&reason)),
            Some(("budget-envelope".to_owned(), "EPIC-01".to_owned()))
        );
        assert_eq!(parse_park_measure("program-dispatch parked x"), None);
    }

    /// The derived planning identity is stable per attempt and distinct
    /// across programs, members, and attempts — the property that makes a
    /// crash between narration and submission converge.
    #[test]
    fn member_planning_request_ids_are_deterministic_and_v7_shaped() {
        let first = derive_member_planning_request_id(program_id(), "EPIC-01", 0);
        assert_eq!(
            first,
            derive_member_planning_request_id(program_id(), "EPIC-01", 0)
        );
        assert_eq!(first.get_version_num(), 7);
        assert_ne!(
            first,
            derive_member_planning_request_id(program_id(), "EPIC-01", 1)
        );
        assert_ne!(
            first,
            derive_member_planning_request_id(program_id(), "EPIC-02", 0)
        );
        assert_ne!(
            first,
            derive_member_planning_request_id(plan_id(0), "EPIC-01", 0)
        );
    }

    fn feature(
        member_id: &str,
        path: &str,
        provides: &str,
        consumes: &str,
    ) -> ProgramFeatureTicket {
        ProgramFeatureTicket {
            member_id: member_id.to_owned(),
            ticket: crate::execution::tickets::FeatureTicket {
                deliverable_paths: vec![path.to_owned()],
                provides: vec![provides.to_owned()],
                consumes: vec![consumes.to_owned()],
                bar_intents: vec!["works end to end".to_owned()],
            },
        }
    }

    /// AC1 (MAMBO-V2-05): dispatch refuses a feature-ticket set with an
    /// unprovided consumed seam fail-closed, naming the seam — and accepts
    /// a mutually consistent set.
    #[test]
    fn dispatch_refuses_an_unprovided_consumed_seam_and_accepts_a_consistent_set() {
        let mut facts = facts(Vec::new());
        facts.feature_tickets = vec![
            feature(
                "EPIC-01",
                "crates/app/src/auth/**",
                "auth-api: login surface",
                "none: standalone",
            ),
            feature(
                "EPIC-02",
                "crates/app/src/profile/**",
                "profile-view: profile page",
                "billing-api: needs invoices",
            ),
        ];
        let refusal = derive(&facts).expect_err("unprovided seam refuses dispatch");
        assert_eq!(
            refusal,
            ProgramDispatchRefusal::SeamConflict(SeamConflict::UnprovidedSeam {
                consumer: "EPIC-02".to_owned(),
                seam: "billing-api".to_owned(),
            })
        );
        assert!(refusal.to_string().contains("billing-api"), "{refusal}");

        // The consistent set dispatches: EPIC-02 consumes a seam EPIC-01
        // provides and the ratified edge EPIC-02 -> EPIC-01 covers it.
        facts.feature_tickets[1].ticket.consumes =
            vec!["auth-api: needs a logged-in session".to_owned()];
        let decision = derive(&facts).expect("consistent set derives");
        assert_eq!(dispatched(&decision), "EPIC-01");
    }

    /// AC2 (park half, record shape): a session-ceiling park reason
    /// carries the checkpoint, codes as `session-ceiling`, and its park
    /// measure round-trips like every other park.
    #[test]
    fn session_ceiling_park_names_the_checkpoint_and_round_trips() {
        let reason = ParkReason::SessionCeiling {
            member_id: "EPIC-02".to_owned(),
            sub_envelope_usd: 75.0,
            raise_usd: 25.0,
            spent_usd: 190.0,
            ceiling_usd: 200.0,
            checkpoint: SessionCheckpoint {
                publication_branch: "mambo/EPIC-02/take-1".to_owned(),
                continuity_ledger_digest: "sha256:abc".to_owned(),
                clauses: vec![feature_sessions::SessionClauseState {
                    clause: "login-works".to_owned(),
                    state: "met".to_owned(),
                }],
            },
        };
        assert_eq!(reason.code(), "session-ceiling");
        assert_eq!(reason.member_id(), "EPIC-02");
        assert!(
            reason.blocked().is_empty(),
            "a ceiling park holds the program"
        );
        let detail = reason.detail();
        assert!(detail.contains("mambo/EPIC-02/take-1"), "{detail}");
        assert!(detail.contains("sha256:abc"), "{detail}");
        assert_eq!(
            parse_park_measure(&park_measure(&reason)),
            Some(("session-ceiling".to_owned(), "EPIC-02".to_owned()))
        );
    }

    /// The session sub-envelope is the ratified allocation plus recorded
    /// engine grants, defaulting to $75 when the ratification names none.
    #[test]
    fn session_sub_envelope_reads_ratified_allocation_plus_grants() {
        let mut facts = facts(Vec::new());
        facts.session_grants.insert("EPIC-01".to_owned(), 25.0);
        assert!((facts.session_sub_envelope_usd("EPIC-01") - 27.0).abs() < f64::EPSILON);
        facts.authority.members[1].budget_usd = 0.0;
        assert!(
            (facts.session_sub_envelope_usd("EPIC-02") - SESSION_SUB_ENVELOPE_DEFAULT_USD).abs()
                < f64::EPSILON
        );
    }

    #[test]
    fn bounded_concurrency_dispatches_disjoint_member_and_holds_overlapping_member() {
        // Two independent members (no DAG edge between EPIC-01 and EPIC-02).
        let mut f = facts(Vec::new());
        f.edges.clear();
        f.lineages.push(MemberLineage {
            member_id: "EPIC-01".to_owned(),
            attempt: 0,
            planning_request_id: derive_member_planning_request_id(f.program_id, "EPIC-01", 0),
            state: MemberLineageState::Running,
        });

        // Disjoint deliverable paths: EPIC-02 dispatches concurrently when N=2.
        f.feature_tickets = vec![
            feature(
                "EPIC-01",
                "products/v4/lib/auth",
                "auth: api",
                "none: standalone",
            ),
            feature(
                "EPIC-02",
                "products/v4/lib/ui",
                "ui: views",
                "none: standalone",
            ),
        ];
        let decision = derive_with_concurrency(&f, 2).expect("disjoint member dispatches");
        assert_eq!(dispatched(&decision), "EPIC-02");

        // Serial default (N=1) still awaits EPIC-01.
        let serial = derive(&f).expect("serial awaits");
        assert!(matches!(
            serial,
            ProgramDispatchDecision::Await { ref member_id, .. } if member_id == "EPIC-01"
        ));

        // Overlapping deliverable paths: holds EPIC-02 and awaits EPIC-01.
        f.feature_tickets[1] = feature(
            "EPIC-02",
            "products/v4/lib/auth/login.ts",
            "ui: views",
            "none: standalone",
        );
        let overlap = derive_with_concurrency(&f, 2).expect("overlap awaits");
        assert!(matches!(
            overlap,
            ProgramDispatchDecision::Await { ref member_id, .. } if member_id == "EPIC-01"
        ));

        // Disjoint paths but secondary budget would exceed envelope: awaits
        // instead of falsely parking the running program.
        f.feature_tickets[1] = feature(
            "EPIC-02",
            "products/v4/lib/ui",
            "ui: views",
            "none: standalone",
        );
        f.envelope_budget_usd = 3.0; // EPIC-01 (2.0) + EPIC-02 (2.0) > 3.0
        let budget_wait = derive_with_concurrency(&f, 2).expect("budget awaits");
        assert!(matches!(
            budget_wait,
            ProgramDispatchDecision::Await { ref member_id, .. } if member_id == "EPIC-01"
        ));

        // program-dag.v0 fallback: empty feature_tickets but disjoint glob
        // member_deliverables still dispatches concurrently.
        f.feature_tickets.clear();
        f.envelope_budget_usd = 100.0;
        f.member_deliverables.insert(
            "EPIC-01".to_owned(),
            vec!["products/v5/lib/session/**".to_owned()],
        );
        f.member_deliverables.insert(
            "EPIC-02".to_owned(),
            vec!["products/v5/components/setup/**".to_owned()],
        );
        let dag_v0_parallel = derive_with_concurrency(&f, 3).expect("dag-v0 disjoint dispatches");
        assert_eq!(dispatched(&dag_v0_parallel), "EPIC-02");
    }
}
