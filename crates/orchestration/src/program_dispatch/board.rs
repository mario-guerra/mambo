//! Ticket-centric program-board read model (dashboard rethink MVP).
//!
//! The operator's question is "where is ticket X in the pipeline?", and
//! the answer must come from the orchestrator's OWN derivations — never
//! from a presentation-layer re-derivation (the recent reader-disagrees
//! bug class). This module is the one read-model surface the dashboard
//! renders: it reuses [`super::facts::assemble_program_dispatch_facts`]
//! (which itself reuses [`crate::autonomy::assemble_plan_facts`] and
//! [`crate::execution::closure::derive`] per member) and lifts the
//! per-take [`crate::execution::closure::ClosureDecision`] fidelity that
//! [`super::MemberLineageState`] deliberately collapses into `Running`.
//!
//! Nothing here derives state independently: [`position_for_decision`]
//! is a total map over [`ClosureDecision`], and [`board_rows`] is a total
//! map over [`super::derive_queue`]'s member statuses. Identical facts
//! always render an identical board.

use std::collections::BTreeMap;

use artifact_store::ArtifactStore;
use uuid::Uuid;

use super::facts::assemble_program_dispatch_facts;
use super::{MemberLineage, MemberStatus, ProgramDispatchFacts, derive_queue_with_limit};
use crate::execution::closure::{ClosureDecision, EscalationDisposition};

/// The pipeline position of one member ticket, at the fidelity the
/// orchestrator's own derivations distinguish. The fixed vocabulary the
/// board renders is exactly this enum — there is no second mapping layer
/// that could disagree with the sequencer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardPosition {
    /// No lineage has ever been narrated for this member
    /// ([`MemberStatus::Unstarted`]). `ready` distinguishes "next in the
    /// dispatch queue" from "held behind unmerged dependencies"
    /// (`blocked_on` on the row names them).
    Queued { ready: bool },
    /// A lineage narration exists but the member's planning chain carries
    /// no evidence yet: narrated, submission pending (the driver's
    /// crash-window convergence state).
    Dispatched,
    /// The planning chain is live but no converged plan exists yet
    /// ([`crate::autonomy::assemble_plan_facts`] has nothing to assemble).
    Planning,
    /// A converged plan parks awaiting a FRESH human approval
    /// (ADR-0012 autonomy bound for T2+ members).
    PlanApproval,
    /// [`ClosureDecision::NextMember`]: the converged plan names its next
    /// ticket but the execution is not yet dispatched (the convergence
    /// hook or the intra-member progression probe owns the dispatch).
    ExecutionQueued {
        next_ticket: String,
        ticket_index: u32,
    },
    /// [`ClosureDecision::InDoubt`]: a dispatch consumption exists with no
    /// terminal evidence — the execution is nominally running (or crashed
    /// mid-flight; the board's staleness signal distinguishes the two by
    /// evidence age, never by a parallel state machine).
    Building { execution_request_id: Uuid },
    /// An escalation parks the member (planning-chain escalation or
    /// [`ClosureDecision::EscalationParked`]). `resolve_request_id` is the
    /// chain the `mambo escalation resolve` verb targets.
    Escalated {
        gate: String,
        disposition: EscalationDisposition,
        resolve_request_id: Uuid,
    },
    /// [`ClosureDecision::PublicationParked`]: accepted, awaiting its
    /// exact-match publication record (`mambo publish`).
    AwaitingPublish { execution_request_id: Uuid },
    /// [`ClosureDecision::GateParked`]: published, awaiting the consumed
    /// gate-GO release (`mambo approve gate`).
    GateHeld {
        gate: String,
        execution_request_id: Uuid,
    },
    /// [`ClosureDecision::Complete`] with no performed-merge record yet:
    /// the merge-policy engine owns the member (`mambo merge`).
    AwaitingMerge { execution_request_id: Option<Uuid> },
    /// A REJECTED disposition left the newest take terminal; the program
    /// dispatch driver owes a fresh lineage at `next_attempt`.
    RetryQueued { next_attempt: u32 },
    /// The bounded retry budget is spent; only a rejected disposition on
    /// the program's retry-exhausted park grants one more attempt.
    RetryExhausted { attempts: u32 },
    /// MERGED per the evidence chain.
    Merged { commit: Option<String> },
}

impl BoardPosition {
    /// The stable position word rendered on the board and in `board.json`.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Queued { .. } => "queued",
            Self::Dispatched => "dispatched",
            Self::Planning => "planning",
            Self::PlanApproval => "plan-approval",
            Self::ExecutionQueued { .. } => "execution-queued",
            Self::Building { .. } => "building",
            Self::Escalated { .. } => "escalated",
            Self::AwaitingPublish { .. } => "awaiting-publish",
            Self::GateHeld { .. } => "gate-held",
            Self::AwaitingMerge { .. } => "awaiting-merge",
            Self::RetryQueued { .. } => "retry-queued",
            Self::RetryExhausted { .. } => "retry-exhausted",
            Self::Merged { .. } => "merged",
        }
    }

    /// Whether machine work is nominally in flight at this position — the
    /// states where evidence silence (no new record in the staleness
    /// window) means "stuck", never "parked on a human".
    #[must_use]
    pub const fn is_machine_running(&self) -> bool {
        matches!(
            self,
            Self::Dispatched
                | Self::Planning
                | Self::ExecutionQueued { .. }
                | Self::Building { .. }
                | Self::RetryQueued { .. }
        )
    }
}

/// The ClosureDecision-fidelity facts of one narrated take, assembled by
/// [`super::facts::assemble_program_dispatch_facts`] from the SAME
/// per-member assessment that derives [`super::MemberLineageState`] — one
/// derivation, two fidelities, zero chance of disagreement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeFacts {
    /// The take's pipeline position.
    pub position: BoardPosition,
    /// Every execution request id in the take's lineage, oldest first —
    /// the evidence chains whose records date this take's liveness.
    pub execution_request_ids: Vec<Uuid>,
}

/// Maps one member plan's [`ClosureDecision`] to its board position —
/// the read-model extraction the proposal calls for:
/// [`super::MemberLineageState`] collapses Publishing/Merging/Building
/// into `Running`; this surfaces the underlying variant from the same
/// derivation instead of re-deriving in presentation SQL.
#[must_use]
pub fn position_for_decision(
    decision: &ClosureDecision,
    lineage_merged: bool,
    merge_commit: Option<String>,
    newest_execution: Option<Uuid>,
) -> BoardPosition {
    match decision {
        ClosureDecision::NextMember {
            ticket_index,
            member_id,
        } => BoardPosition::ExecutionQueued {
            next_ticket: member_id.clone(),
            ticket_index: *ticket_index,
        },
        ClosureDecision::InDoubt {
            execution_request_id,
            ..
        } => BoardPosition::Building {
            execution_request_id: *execution_request_id,
        },
        ClosureDecision::EscalationParked {
            gate,
            disposition,
            execution_request_id,
            ..
        } => BoardPosition::Escalated {
            gate: gate.clone(),
            disposition: *disposition,
            resolve_request_id: *execution_request_id,
        },
        ClosureDecision::PublicationParked {
            execution_request_id,
            ..
        } => BoardPosition::AwaitingPublish {
            execution_request_id: *execution_request_id,
        },
        ClosureDecision::GateParked {
            gate,
            execution_request_id,
            ..
        } => BoardPosition::GateHeld {
            gate: gate.clone(),
            execution_request_id: *execution_request_id,
        },
        ClosureDecision::Complete => {
            if lineage_merged {
                BoardPosition::Merged {
                    commit: merge_commit,
                }
            } else {
                BoardPosition::AwaitingMerge {
                    execution_request_id: newest_execution,
                }
            }
        }
    }
}

/// One terminal prior take, collapsed behind the live lineage by default
/// (proposal Q1 default: dead takes/retries render as a "N prior"
/// marker, expandable; the run detail pages hold the full drill-down).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorTake {
    pub attempt: u32,
    pub planning_request_id: Uuid,
    /// The program sequencer's own state word for the take.
    pub state: String,
}

/// One member row of the program board.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardRow {
    pub member_id: String,
    pub title: String,
    /// The member's pipeline position, at the sequencer's own fidelity.
    pub position: BoardPosition,
    /// The program sequencer's status word for the member
    /// ([`MemberStatus::as_str`]) — the coarse state the dispatch
    /// derivation itself acts on.
    pub status: String,
    /// The live take's zero-based attempt ordinal, when one exists.
    pub attempt: Option<u32>,
    /// The live take's planning request id (the member's run-detail link).
    pub planning_request_id: Option<Uuid>,
    /// The live execution request id, when the position names one.
    pub execution_request_id: Option<Uuid>,
    /// Earlier (terminal) takes, collapsed by default (proposal Q1).
    pub prior_takes: Vec<PriorTake>,
    /// Direct dependencies not yet merged — why a queued member is held.
    pub blocked_on: Vec<String>,
    /// Every evidence chain whose records date this member's liveness:
    /// the live take's planning chain plus its execution chains.
    pub evidence_request_ids: Vec<Uuid>,
    /// The member's ratified budget allocation.
    pub budget_usd: f64,
}

/// One directed dependency edge in the ratified program DAG: `from`
/// depends on `to` (so `to` must merge before `from` can run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEdge {
    pub from: String,
    pub to: String,
}

/// The assembled program board: the rollup plus one row per ratified
/// member, in build order.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramBoard {
    pub program_id: Uuid,
    pub purpose: String,
    pub paused: bool,
    pub envelope_budget_usd: f64,
    pub spent_usd: f64,
    pub rows: Vec<BoardRow>,
    pub edges: Vec<BoardEdge>,
}

/// Derives the board rows from the sequencer's own facts. Pure: the same
/// facts that drive dispatch drive the board, so the two can never
/// disagree about where a ticket is.
///
/// # Errors
///
/// Propagates [`super::ProgramDispatchRefusal`]'s message when the facts
/// are invalid or ambiguous — the board fails closed exactly where the
/// sequencer does, rather than rendering a guess.
pub fn board_rows(
    facts: &ProgramDispatchFacts,
    takes: &BTreeMap<Uuid, TakeFacts>,
) -> Result<Vec<BoardRow>, String> {
    let max_in_flight = facts.authority.members.len().max(1);
    let queue =
        derive_queue_with_limit(facts, max_in_flight).map_err(|refusal| refusal.to_string())?;
    let mut rows = Vec::with_capacity(queue.statuses.len());
    for (member_id, status) in &queue.statuses {
        let member = facts
            .authority
            .members
            .iter()
            .find(|member| &member.id == member_id)
            .expect("queue statuses come from the authority roster");
        // The member's takes in attempt order; the newest is the live (or
        // governing terminal) one, everything earlier is collapsed
        // history (proposal Q1 default).
        let mut lineages: Vec<&MemberLineage> = facts
            .lineages
            .iter()
            .filter(|lineage| &lineage.member_id == member_id)
            .collect();
        lineages.sort_by_key(|lineage| lineage.attempt);
        let newest = lineages.last().copied();
        let prior_takes: Vec<PriorTake> = lineages
            .iter()
            .rev()
            .skip(1)
            .map(|lineage| PriorTake {
                attempt: lineage.attempt,
                planning_request_id: lineage.planning_request_id,
                state: takes
                    .get(&lineage.planning_request_id)
                    .map_or("narrated", |take| take.position.as_str())
                    .to_owned(),
            })
            .collect();

        let newest_take = newest.and_then(|lineage| takes.get(&lineage.planning_request_id));
        let position = match status {
            MemberStatus::Unstarted => BoardPosition::Queued {
                ready: queue.ready.contains(member_id),
            },
            MemberStatus::Retryable { next_attempt } => BoardPosition::RetryQueued {
                next_attempt: *next_attempt,
            },
            MemberStatus::RetryExhausted { attempts } => BoardPosition::RetryExhausted {
                attempts: *attempts,
            },
            // Running, AwaitingHumanApproval, Escalated, and Merged all
            // carry a governing take whose assessed position holds the
            // fidelity ("Dispatched" is the narrated-but-unassessed
            // crash-window convergence state).
            MemberStatus::Running { .. }
            | MemberStatus::AwaitingHumanApproval { .. }
            | MemberStatus::Escalated { .. }
            | MemberStatus::Merged { .. } => {
                newest_take.map_or(BoardPosition::Dispatched, |take| take.position.clone())
            }
        };

        // Direct dependencies not yet merged, in edge order — why a
        // queued member is held (the sequencer's own readiness rule:
        // only MERGED satisfies an edge).
        let blocked_on: Vec<String> = facts
            .edges
            .iter()
            .filter(|edge| &edge.from == member_id)
            .filter(|edge| {
                !queue
                    .status(&edge.to)
                    .is_some_and(super::MemberStatus::is_merged)
            })
            .map(|edge| edge.to.clone())
            .collect();

        let execution_request_id = match &position {
            BoardPosition::Building {
                execution_request_id,
            }
            | BoardPosition::AwaitingPublish {
                execution_request_id,
            }
            | BoardPosition::GateHeld {
                execution_request_id,
                ..
            } => Some(*execution_request_id),
            BoardPosition::AwaitingMerge {
                execution_request_id,
            } => *execution_request_id,
            BoardPosition::Escalated {
                resolve_request_id, ..
            } => Some(*resolve_request_id),
            _ => None,
        };

        let mut evidence_request_ids = Vec::new();
        if let Some(lineage) = newest {
            evidence_request_ids.push(lineage.planning_request_id);
            if let Some(take) = newest_take {
                evidence_request_ids.extend(take.execution_request_ids.iter().copied());
            }
        }

        rows.push(BoardRow {
            member_id: member_id.clone(),
            title: member.title.clone(),
            position,
            status: status.as_str().to_owned(),
            attempt: newest.map(|lineage| lineage.attempt),
            planning_request_id: newest.map(|lineage| lineage.planning_request_id),
            execution_request_id,
            prior_takes,
            blocked_on,
            evidence_request_ids,
            budget_usd: member.budget_usd,
        });
    }
    Ok(rows)
}

/// Assembles the complete board for one program through the dispatch
/// sequencer's own fact assembly — one derivation serves the driver, the
/// CLI queue view, and the board.
///
/// # Errors
///
/// Propagates fact-assembly and derivation failures as operator-readable
/// messages (e.g. "no ratified program-authority record").
pub async fn assemble_program_board(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
) -> Result<ProgramBoard, String> {
    let context = assemble_program_dispatch_facts(pool, artifacts, program_id).await?;
    let rows = board_rows(&context.facts, &context.takes)?;
    let edges = context
        .facts
        .edges
        .iter()
        .map(|edge| BoardEdge {
            from: edge.from.clone(),
            to: edge.to.clone(),
        })
        .collect();
    Ok(ProgramBoard {
        program_id,
        purpose: context.program.purpose.clone(),
        paused: context.facts.paused,
        envelope_budget_usd: context.facts.effective_envelope_usd(),
        spent_usd: context.facts.spent_usd,
        rows,
        edges,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{MemberLineageState, derive_member_planning_request_id};
    use super::*;
    use crate::program_authority::{
        AuthorityMember, PROGRAM_AUTHORITY_SCHEMA_VERSION, ProgramAuthority,
    };
    use contracts::{RiskTier, program_dag::DagEdge};

    const DIGEST: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const TREE: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn program_id() -> Uuid {
        Uuid::parse_str("01900000-0000-7000-8000-000000000337").expect("fixture")
    }

    fn exec_id(n: u8) -> Uuid {
        Uuid::parse_str(&format!("01900000-0000-7000-8000-0000000000{n:02x}")).expect("fixture")
    }

    fn member(id: &str, tier: RiskTier) -> AuthorityMember {
        AuthorityMember {
            id: id.to_owned(),
            path: format!("docs/tickets/program/{id}.md"),
            title: format!("{id} title"),
            risk_tier: tier,
            budget_usd: 2.0,
        }
    }

    fn edge(from: &str, to: &str) -> DagEdge {
        DagEdge {
            from: from.to_owned(),
            to: to.to_owned(),
        }
    }

    /// A,B where B depends on A — enough topology for queued-vs-blocked.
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
                    member("EPIC-01", RiskTier::T0),
                    member("EPIC-02", RiskTier::T0),
                ],
            },
            edges: vec![edge("EPIC-02", "EPIC-01")],
            lineages,
            envelope_budget_usd: 100.0,
            spent_usd: 0.0,
            paused: false,
            retry_grants: std::collections::BTreeMap::new(),
            budget_grants: std::collections::BTreeMap::new(),
            feature_tickets: Vec::new(),
            session_grants: std::collections::BTreeMap::new(),
            member_deliverables: std::collections::BTreeMap::new(),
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

    fn takes(entries: Vec<(Uuid, BoardPosition, Vec<Uuid>)>) -> BTreeMap<Uuid, TakeFacts> {
        entries
            .into_iter()
            .map(|(id, position, execution_request_ids)| {
                (
                    id,
                    TakeFacts {
                        position,
                        execution_request_ids,
                    },
                )
            })
            .collect()
    }

    /// Every ClosureDecision variant maps to exactly one board position,
    /// so the board's vocabulary is the sequencer's — never a guess.
    #[test]
    fn closure_decisions_map_to_board_positions() {
        let cases: Vec<(ClosureDecision, BoardPosition)> = vec![
            (
                ClosureDecision::NextMember {
                    ticket_index: 2,
                    member_id: "SALSA-T-2".to_owned(),
                },
                BoardPosition::ExecutionQueued {
                    next_ticket: "SALSA-T-2".to_owned(),
                    ticket_index: 2,
                },
            ),
            (
                ClosureDecision::InDoubt {
                    ticket_index: 0,
                    member_id: "SALSA-T-0".to_owned(),
                    execution_request_id: exec_id(1),
                },
                BoardPosition::Building {
                    execution_request_id: exec_id(1),
                },
            ),
            (
                ClosureDecision::EscalationParked {
                    ticket_index: 0,
                    member_id: "SALSA-T-0".to_owned(),
                    execution_request_id: exec_id(2),
                    gate: "quality-gate".to_owned(),
                    disposition: EscalationDisposition::Unresolved,
                },
                BoardPosition::Escalated {
                    gate: "quality-gate".to_owned(),
                    disposition: EscalationDisposition::Unresolved,
                    resolve_request_id: exec_id(2),
                },
            ),
            (
                ClosureDecision::PublicationParked {
                    ticket_index: 0,
                    member_id: "SALSA-T-0".to_owned(),
                    execution_request_id: exec_id(3),
                    result_tree_digest: TREE.to_owned(),
                },
                BoardPosition::AwaitingPublish {
                    execution_request_id: exec_id(3),
                },
            ),
            (
                ClosureDecision::GateParked {
                    ticket_index: 0,
                    member_id: "SALSA-T-0".to_owned(),
                    gate: "gate-d".to_owned(),
                    execution_request_id: exec_id(4),
                    result_tree_digest: TREE.to_owned(),
                    expected_consumer_key: "gate-go:key".to_owned(),
                },
                BoardPosition::GateHeld {
                    gate: "gate-d".to_owned(),
                    execution_request_id: exec_id(4),
                },
            ),
        ];
        for (decision, expected) in cases {
            assert_eq!(
                position_for_decision(&decision, false, None, None),
                expected,
                "decision {decision:?}"
            );
        }
        // Complete splits on the performed-merge record: the merge-policy
        // engine owns the gap between accepted-published and merged.
        assert_eq!(
            position_for_decision(&ClosureDecision::Complete, false, None, Some(exec_id(5))),
            BoardPosition::AwaitingMerge {
                execution_request_id: Some(exec_id(5))
            }
        );
        assert_eq!(
            position_for_decision(
                &ClosureDecision::Complete,
                true,
                Some("8d04c91".to_owned()),
                Some(exec_id(5))
            ),
            BoardPosition::Merged {
                commit: Some("8d04c91".to_owned())
            }
        );
    }

    /// An unstarted member is Queued; readiness and the held-behind
    /// dependency list come from the sequencer's own queue derivation.
    #[test]
    fn unstarted_members_are_queued_with_their_unmerged_dependencies_named() {
        let rows = board_rows(&facts(Vec::new()), &BTreeMap::new()).expect("derives");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].position, BoardPosition::Queued { ready: true });
        assert!(rows[0].blocked_on.is_empty());
        assert_eq!(rows[1].position, BoardPosition::Queued { ready: false });
        assert_eq!(rows[1].blocked_on, vec!["EPIC-01".to_owned()]);
    }

    /// A Running member renders its take's ClosureDecision-fidelity
    /// position — the exact detail MemberLineageState::Running collapses.
    #[test]
    fn running_members_surface_their_take_position() {
        let live = lineage("EPIC-01", 0, MemberLineageState::Running);
        let planning = live.planning_request_id;
        let rows = board_rows(
            &facts(vec![live]),
            &takes(vec![(
                planning,
                BoardPosition::Building {
                    execution_request_id: exec_id(1),
                },
                vec![exec_id(1)],
            )]),
        )
        .expect("derives");
        assert_eq!(
            rows[0].position,
            BoardPosition::Building {
                execution_request_id: exec_id(1)
            }
        );
        assert_eq!(rows[0].execution_request_id, Some(exec_id(1)));
        assert_eq!(rows[0].evidence_request_ids, vec![planning, exec_id(1)]);
        assert_eq!(rows[0].attempt, Some(0));
    }

    /// A narrated lineage whose chain was not assessable yet (the
    /// crash-window convergence state) renders Dispatched, never blank.
    #[test]
    fn narrated_but_unassessed_takes_render_dispatched() {
        let rows = board_rows(
            &facts(vec![lineage("EPIC-01", 0, MemberLineageState::Running)]),
            &BTreeMap::new(),
        )
        .expect("derives");
        assert_eq!(rows[0].position, BoardPosition::Dispatched);
    }

    /// Dead takes collapse behind the live lineage (proposal Q1 default):
    /// the retried member's position is the NEWEST take's, with the
    /// rejected prior take listed as collapsed history.
    #[test]
    fn prior_takes_collapse_behind_the_live_lineage() {
        let rejected = lineage(
            "EPIC-01",
            0,
            MemberLineageState::Escalated {
                gate: "quality-gate".to_owned(),
                disposition: EscalationDisposition::Rejected,
            },
        );
        let live = lineage("EPIC-01", 1, MemberLineageState::Running);
        let rejected_planning = rejected.planning_request_id;
        let live_planning = live.planning_request_id;
        let rows = board_rows(
            &facts(vec![rejected, live]),
            &takes(vec![
                (
                    rejected_planning,
                    BoardPosition::Escalated {
                        gate: "quality-gate".to_owned(),
                        disposition: EscalationDisposition::Rejected,
                        resolve_request_id: exec_id(1),
                    },
                    vec![exec_id(1)],
                ),
                (live_planning, BoardPosition::Planning, vec![]),
            ]),
        )
        .expect("derives");
        assert_eq!(rows[0].position, BoardPosition::Planning);
        assert_eq!(rows[0].attempt, Some(1));
        assert_eq!(rows[0].prior_takes.len(), 1);
        assert_eq!(rows[0].prior_takes[0].attempt, 0);
        assert_eq!(rows[0].prior_takes[0].state, "escalated");
        // Liveness scope is the LIVE take's chains only.
        assert_eq!(rows[0].evidence_request_ids, vec![live_planning]);
    }

    /// The park family maps one-to-one: human-approval, escalation,
    /// retry-queued, retry-exhausted, and merged members each render the
    /// sequencer's own state.
    #[test]
    fn parked_and_terminal_statuses_map_to_their_positions() {
        let approval = lineage("EPIC-01", 0, MemberLineageState::AwaitingHumanApproval);
        let planning = approval.planning_request_id;
        let rows = board_rows(
            &facts(vec![approval]),
            &takes(vec![(planning, BoardPosition::PlanApproval, vec![])]),
        )
        .expect("derives");
        assert_eq!(rows[0].position, BoardPosition::PlanApproval);
        assert_eq!(rows[0].status, "awaiting-human-approval");

        // A rejected take under the retry budget queues a retry…
        let rows = board_rows(
            &facts(vec![lineage(
                "EPIC-01",
                0,
                MemberLineageState::Escalated {
                    gate: "quality-gate".to_owned(),
                    disposition: EscalationDisposition::Rejected,
                },
            )]),
            &BTreeMap::new(),
        )
        .expect("derives");
        assert_eq!(
            rows[0].position,
            BoardPosition::RetryQueued { next_attempt: 1 }
        );

        // …and an exhausted budget parks on the operator.
        let rows = board_rows(
            &facts(vec![
                lineage(
                    "EPIC-01",
                    0,
                    MemberLineageState::Escalated {
                        gate: "quality-gate".to_owned(),
                        disposition: EscalationDisposition::Rejected,
                    },
                ),
                lineage(
                    "EPIC-01",
                    1,
                    MemberLineageState::Escalated {
                        gate: "quality-gate".to_owned(),
                        disposition: EscalationDisposition::Rejected,
                    },
                ),
            ]),
            &BTreeMap::new(),
        )
        .expect("derives");
        assert_eq!(
            rows[0].position,
            BoardPosition::RetryExhausted { attempts: 2 }
        );

        let merged = lineage("EPIC-01", 0, MemberLineageState::Merged);
        let planning = merged.planning_request_id;
        let rows = board_rows(
            &facts(vec![merged]),
            &takes(vec![(
                planning,
                BoardPosition::Merged {
                    commit: Some("8d04c91".to_owned()),
                },
                vec![exec_id(1)],
            )]),
        )
        .expect("derives");
        assert_eq!(
            rows[0].position,
            BoardPosition::Merged {
                commit: Some("8d04c91".to_owned())
            }
        );
        // The merged member satisfies its dependent's edge.
        assert_eq!(rows[1].position, BoardPosition::Queued { ready: true });
        assert!(rows[1].blocked_on.is_empty());
    }

    /// The board fails closed exactly where the sequencer does: invalid
    /// facts refuse rather than render a guess.
    #[test]
    fn invalid_facts_refuse_rather_than_render() {
        let mut invalid = facts(Vec::new());
        invalid.authority.members.clear();
        assert!(board_rows(&invalid, &BTreeMap::new()).is_err());
    }
}
