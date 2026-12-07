//! Pure plan-closure derivation (SALSA-3-24 T1).
//!
//! A stateless sequencer over immutable durable facts: given one converged
//! plan's members, its execution lineage (parsed from planning-chain
//! consumption narrations), execution terminals, publication-ledger rows,
//! and gate-GO release narrations, derive exactly ONE next action. No
//! cursor, no mutable progression state, no persistence — every invocation
//! re-derives from facts the caller read from durable stores.
//!
//! Dependency boundary (discovery §7): publication facts arrive as typed
//! input structs; this module never links `gh` (which depends on
//! `orchestration` — the reverse edge would be a cycle). The adapter that
//! assembles [`PlanFacts`] from live stores is `mambo-cli`.

use uuid::Uuid;

use super::is_sha256_digest;

/// One decomposition member, in boundary-line order, with its parsed
/// fail-closed gate declaration (see [`super::tickets::member_gate`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberFacts {
    /// Zero-based decomposition index.
    pub ticket_index: u32,
    /// Full member identifier, e.g. `SALSA-3-24-T1`.
    pub member_id: String,
    /// The member's gate identifier, when declared.
    pub gate: Option<String>,
}

/// The accountable human disposition state of an escalated execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscalationDisposition {
    /// No disposition-resolution record exists yet.
    Unresolved,
    /// The latest disposition-resolution record accepted the escalation.
    Accepted,
    /// The latest disposition-resolution record rejected the escalation —
    /// the execution is dead and may be superseded by a re-armed retry
    /// (gap #62).
    Rejected,
}

impl EscalationDisposition {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unresolved => "unresolved",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }
}

/// The durable terminal outcome of one dispatched member execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberOutcome {
    /// Accepted terminal with the exact accepted result-tree digest
    /// (`result-tree.v1=` terminal measure).
    Converged { result_tree_digest: String },
    /// Escalated terminal with its accountable disposition state. An
    /// escalated member parks; only a REJECTED disposition marks the
    /// execution dead and supersedable by a re-armed retry lineage entry
    /// (gap #62); accepted or unresolved escalations never are.
    Escalated {
        gate: String,
        disposition: EscalationDisposition,
    },
}

/// One execution lineage entry: a dispatch-approval consumption narration
/// on the planning chain, plus that execution's terminal state when one
/// exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberExecution {
    /// The execution request id embedded in the consumer key.
    pub request_id: Uuid,
    /// The member index embedded in the consumer key.
    pub ticket_index: u32,
    /// The plan digest the consumption asserted.
    pub asserted_plan_digest: String,
    /// `None` = consumption narrated but no terminal evidence (in-doubt).
    pub outcome: Option<MemberOutcome>,
}

/// One publication-ledger row (request-keyed, digest-bound).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicationFact {
    pub request_id: Uuid,
    pub result_tree_digest: String,
}

/// One gate-GO consumption narration from the planning chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateReleaseFact {
    pub gate: String,
    pub approved_digest: String,
    pub consumer_key: String,
}

/// Every durable fact the sequencer consumes. The caller derives all of it
/// from the planning evidence chain, the decomposition artifact, execution
/// evidence chains, the approvals ledger, and the publication ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFacts {
    pub planning_request_id: Uuid,
    /// The converged source-plan digest the lineage must assert.
    pub plan_digest: String,
    /// All members, zero-based boundary order.
    pub members: Vec<MemberFacts>,
    /// Execution lineage parsed from `execution:` consumption narrations.
    pub executions: Vec<MemberExecution>,
    /// Publication-ledger rows for the lineage's execution requests.
    pub publications: Vec<PublicationFact>,
    /// Gate-GO release narrations (`gate-go:` consumption entries).
    pub gate_releases: Vec<GateReleaseFact>,
}

/// Exactly one derived next action (plan T1 §2). Every variant carries the
/// operator-actionable context the dispositions need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClosureDecision {
    /// The next member eligible for dispatch.
    NextMember {
        ticket_index: u32,
        member_id: String,
    },
    /// An accepted member awaits its exact-match publication record.
    PublicationParked {
        ticket_index: u32,
        member_id: String,
        execution_request_id: Uuid,
        result_tree_digest: String,
    },
    /// An accepted, exactly published, gated member awaits its consumed +
    /// narrated gate-GO approval under `expected_consumer_key`.
    GateParked {
        ticket_index: u32,
        member_id: String,
        gate: String,
        execution_request_id: Uuid,
        result_tree_digest: String,
        expected_consumer_key: String,
    },
    /// An escalated member blocks the plan (whatever its disposition). A
    /// `Rejected` disposition names the dead execution a re-arm
    /// (`execute --retry`) may supersede when its defects are
    /// environment-class (gap #62) or quality-class (gap #77).
    EscalationParked {
        ticket_index: u32,
        member_id: String,
        execution_request_id: Uuid,
        gate: String,
        disposition: EscalationDisposition,
    },
    /// A dispatch consumption exists with no terminal evidence: the
    /// execution may still be running (or crashed mid-flight) — nothing
    /// may be dispatched until it concludes or is reconciled.
    InDoubt {
        ticket_index: u32,
        member_id: String,
        execution_request_id: Uuid,
    },
    /// Every member is accepted, exactly published, and (where gated)
    /// released.
    Complete,
}

/// A fail-closed refusal: the durable facts are invalid or ambiguous and
/// no action may be derived from them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClosureRefusal {
    /// The decomposition has no members.
    NoMembers,
    /// Two or more execution lineages exist for one member — the
    /// acknowledged concurrent-dispatch race, surfaced for the operator.
    DuplicateLineage {
        ticket_index: u32,
        execution_request_ids: Vec<Uuid>,
    },
    /// A lineage entry names a member index outside the decomposition.
    LineageIndexOutOfRange {
        execution_request_id: Uuid,
        ticket_index: u32,
        members: u32,
    },
    /// A lineage entry asserted a different plan digest than the converged
    /// plan — mismatched member/digest binding.
    LineageDigestMismatch {
        execution_request_id: Uuid,
        asserted_plan_digest: String,
        plan_digest: String,
    },
    /// A later member has lineage while an earlier member has none:
    /// sequential progression was violated or facts are incomplete.
    LineageGap {
        missing_index: u32,
        later_index: u32,
    },
    /// The publication ledger binds this execution request to a DIFFERENT
    /// result-tree digest than its accepted terminal — ambiguous
    /// publication facts.
    PublicationConflict {
        ticket_index: u32,
        execution_request_id: Uuid,
        ledger_digest: String,
        result_tree_digest: String,
    },
}

impl std::fmt::Display for ClosureRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMembers => write!(formatter, "the decomposition declares no members"),
            Self::DuplicateLineage {
                ticket_index,
                execution_request_ids,
            } => write!(
                formatter,
                "member index {ticket_index} has {} execution lineages ({}); duplicate \
                 dispatch must be reconciled by the operator before any progression",
                execution_request_ids.len(),
                execution_request_ids
                    .iter()
                    .map(Uuid::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::LineageIndexOutOfRange {
                execution_request_id,
                ticket_index,
                members,
            } => write!(
                formatter,
                "execution {execution_request_id} names member index {ticket_index}, out of \
                 range for {members} member(s)"
            ),
            Self::LineageDigestMismatch {
                execution_request_id,
                asserted_plan_digest,
                plan_digest,
            } => write!(
                formatter,
                "execution {execution_request_id} asserted plan digest \
                 {asserted_plan_digest} but the converged plan digest is {plan_digest}"
            ),
            Self::LineageGap {
                missing_index,
                later_index,
            } => write!(
                formatter,
                "member index {missing_index} has no execution lineage while later member \
                 index {later_index} does; sequential lineage is ambiguous"
            ),
            Self::PublicationConflict {
                ticket_index,
                execution_request_id,
                ledger_digest,
                result_tree_digest,
            } => write!(
                formatter,
                "publication ledger binds execution {execution_request_id} (member index \
                 {ticket_index}) to digest {ledger_digest}, but its accepted result-tree \
                 digest is {result_tree_digest}"
            ),
        }
    }
}

impl std::error::Error for ClosureRefusal {}

/// The deterministic gate-GO consumer key (discovery §5): pure function of
/// durable facts, distinct by construction from every dispatch key.
#[must_use]
pub fn gate_go_consumer_key(
    planning_request_id: &Uuid,
    ticket_index: u32,
    gate: &str,
    result_tree_digest: &str,
) -> String {
    format!("gate-go:{planning_request_id}:{ticket_index}:{gate}:{result_tree_digest}")
}

/// A dispatch consumer key parsed back into its durable identity fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedExecutionKey {
    pub execution_request_id: Uuid,
    pub planning_request_id: Uuid,
    pub ticket_index: u32,
    pub asserted_plan_digest: String,
}

/// Parses an `execution:{exec}:{planning}:{index}:{digest}` consumer key
/// (the format minted by [`super::ExecutionRequest::consumer_key`]).
/// Returns `None` for any other key (e.g. `gate-go:` releases).
#[must_use]
pub fn parse_execution_consumer_key(key: &str) -> Option<ParsedExecutionKey> {
    let rest = key.strip_prefix("execution:")?;
    let (execution, rest) = rest.split_at_checked(36)?;
    let execution_request_id = Uuid::parse_str(execution).ok()?;
    let rest = rest.strip_prefix(':')?;
    let (planning, rest) = rest.split_at_checked(36)?;
    let planning_request_id = Uuid::parse_str(planning).ok()?;
    let rest = rest.strip_prefix(':')?;
    let (index, digest) = rest.split_once(':')?;
    let ticket_index: u32 = index.parse().ok()?;
    if !is_sha256_digest(digest) {
        return None;
    }
    Some(ParsedExecutionKey {
        execution_request_id,
        planning_request_id,
        ticket_index,
        asserted_plan_digest: digest.to_owned(),
    })
}

/// A dead lineage entry: an escalated terminal whose accountable
/// disposition is REJECTED. Dead entries may be superseded by exactly one
/// live re-arm entry for the same member (gap #62); every other entry is
/// live.
fn is_dead(execution: &MemberExecution) -> bool {
    matches!(
        execution.outcome,
        Some(MemberOutcome::Escalated {
            disposition: EscalationDisposition::Rejected,
            ..
        })
    )
}

/// Derives exactly one next action from durable facts, failing closed on
/// invalid or ambiguous lineage (plan T1 §2). Pure: no IO, no state.
///
/// # Errors
///
/// [`ClosureRefusal`] when the facts are invalid or ambiguous; no action
/// may be taken until the operator reconciles them.
pub fn derive(facts: &PlanFacts) -> Result<ClosureDecision, ClosureRefusal> {
    let member_count = u32::try_from(facts.members.len()).unwrap_or(u32::MAX);
    if facts.members.is_empty() {
        return Err(ClosureRefusal::NoMembers);
    }

    // Validate every lineage entry before deriving anything.
    for execution in &facts.executions {
        if execution.asserted_plan_digest != facts.plan_digest {
            return Err(ClosureRefusal::LineageDigestMismatch {
                execution_request_id: execution.request_id,
                asserted_plan_digest: execution.asserted_plan_digest.clone(),
                plan_digest: facts.plan_digest.clone(),
            });
        }
        if execution.ticket_index >= member_count {
            return Err(ClosureRefusal::LineageIndexOutOfRange {
                execution_request_id: execution.request_id,
                ticket_index: execution.ticket_index,
                members: member_count,
            });
        }
    }
    for member in &facts.members {
        // Dead entries (escalated with a REJECTED disposition) are
        // legitimately superseded retry lineage (gap #62); at most one
        // live entry may exist per member.
        let live: Vec<&MemberExecution> = facts
            .executions
            .iter()
            .filter(|execution| {
                execution.ticket_index == member.ticket_index && !is_dead(execution)
            })
            .collect();
        if live.len() > 1 {
            return Err(ClosureRefusal::DuplicateLineage {
                ticket_index: member.ticket_index,
                execution_request_ids: live.iter().map(|entry| entry.request_id).collect(),
            });
        }
    }
    let max_lineage_index = facts
        .executions
        .iter()
        .map(|execution| execution.ticket_index)
        .max();

    // Walk members in boundary order; the first incomplete member decides.
    for member in &facts.members {
        // The member's governing lineage entry: the single live entry when
        // one exists, otherwise the latest dead (reject-disposed) entry in
        // narration order. A reject alone never advances the plan; only
        // an explicit re-arm supersedes it.
        let execution = facts
            .executions
            .iter()
            .find(|execution| execution.ticket_index == member.ticket_index && !is_dead(execution))
            .or_else(|| {
                facts
                    .executions
                    .iter()
                    .rev()
                    .find(|execution| execution.ticket_index == member.ticket_index)
            });
        let Some(execution) = execution else {
            if let Some(later) = max_lineage_index
                && later > member.ticket_index
            {
                return Err(ClosureRefusal::LineageGap {
                    missing_index: member.ticket_index,
                    later_index: later,
                });
            }
            return Ok(ClosureDecision::NextMember {
                ticket_index: member.ticket_index,
                member_id: member.member_id.clone(),
            });
        };
        let Some(outcome) = &execution.outcome else {
            return Ok(ClosureDecision::InDoubt {
                ticket_index: member.ticket_index,
                member_id: member.member_id.clone(),
                execution_request_id: execution.request_id,
            });
        };
        let result_tree_digest = match outcome {
            MemberOutcome::Escalated { gate, disposition } => {
                return Ok(ClosureDecision::EscalationParked {
                    ticket_index: member.ticket_index,
                    member_id: member.member_id.clone(),
                    execution_request_id: execution.request_id,
                    gate: gate.clone(),
                    disposition: *disposition,
                });
            }
            MemberOutcome::Converged { result_tree_digest } => result_tree_digest,
        };
        // Publication: exact execution-request + result-tree-digest match.
        let publications: Vec<&PublicationFact> = facts
            .publications
            .iter()
            .filter(|publication| publication.request_id == execution.request_id)
            .collect();
        if let Some(conflict) = publications
            .iter()
            .find(|publication| &publication.result_tree_digest != result_tree_digest)
        {
            return Err(ClosureRefusal::PublicationConflict {
                ticket_index: member.ticket_index,
                execution_request_id: execution.request_id,
                ledger_digest: conflict.result_tree_digest.clone(),
                result_tree_digest: result_tree_digest.clone(),
            });
        }
        if publications.is_empty() {
            return Ok(ClosureDecision::PublicationParked {
                ticket_index: member.ticket_index,
                member_id: member.member_id.clone(),
                execution_request_id: execution.request_id,
                result_tree_digest: result_tree_digest.clone(),
            });
        }
        // Gate: a consumed gate-GO narration under the deterministic key,
        // binding the member gate and the exact accepted digest.
        if let Some(gate) = &member.gate {
            let expected_consumer_key = gate_go_consumer_key(
                &facts.planning_request_id,
                member.ticket_index,
                gate,
                result_tree_digest,
            );
            let released = facts.gate_releases.iter().any(|release| {
                release.consumer_key == expected_consumer_key
                    && &release.gate == gate
                    && &release.approved_digest == result_tree_digest
            });
            if !released {
                return Ok(ClosureDecision::GateParked {
                    ticket_index: member.ticket_index,
                    member_id: member.member_id.clone(),
                    gate: gate.clone(),
                    execution_request_id: execution.request_id,
                    result_tree_digest: result_tree_digest.clone(),
                    expected_consumer_key,
                });
            }
        }
    }
    Ok(ClosureDecision::Complete)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN_DIGEST: &str =
        "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const TREE_A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const TREE_B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn planning_id() -> Uuid {
        Uuid::parse_str("01900000-0000-7000-8000-00000000aaaa").unwrap()
    }

    fn exec_id(n: u8) -> Uuid {
        Uuid::parse_str(&format!("01900000-0000-7000-8000-0000000000{n:02x}")).unwrap()
    }

    fn members(gates: &[Option<&str>]) -> Vec<MemberFacts> {
        gates
            .iter()
            .enumerate()
            .map(|(index, gate)| MemberFacts {
                ticket_index: u32::try_from(index).unwrap(),
                member_id: format!("SALSA-T-{index}"),
                gate: gate.map(str::to_owned),
            })
            .collect()
    }

    fn converged(index: u32, tree: &str) -> MemberExecution {
        MemberExecution {
            request_id: exec_id(u8::try_from(index).unwrap()),
            ticket_index: index,
            asserted_plan_digest: PLAN_DIGEST.to_owned(),
            outcome: Some(MemberOutcome::Converged {
                result_tree_digest: tree.to_owned(),
            }),
        }
    }

    fn published(index: u32, tree: &str) -> PublicationFact {
        PublicationFact {
            request_id: exec_id(u8::try_from(index).unwrap()),
            result_tree_digest: tree.to_owned(),
        }
    }

    fn release(index: u32, gate: &str, tree: &str) -> GateReleaseFact {
        GateReleaseFact {
            gate: gate.to_owned(),
            approved_digest: tree.to_owned(),
            consumer_key: gate_go_consumer_key(&planning_id(), index, gate, tree),
        }
    }

    fn facts(
        members: Vec<MemberFacts>,
        executions: Vec<MemberExecution>,
        publications: Vec<PublicationFact>,
        gate_releases: Vec<GateReleaseFact>,
    ) -> PlanFacts {
        PlanFacts {
            planning_request_id: planning_id(),
            plan_digest: PLAN_DIGEST.to_owned(),
            members,
            executions,
            publications,
            gate_releases,
        }
    }

    #[test]
    fn first_member_of_a_fresh_plan_is_eligible() {
        let facts = facts(members(&[None, None]), vec![], vec![], vec![]);
        assert_eq!(
            derive(&facts),
            Ok(ClosureDecision::NextMember {
                ticket_index: 0,
                member_id: "SALSA-T-0".to_owned()
            })
        );
    }

    #[test]
    fn accepted_and_published_prior_member_yields_next_eligible() {
        let facts = facts(
            members(&[None, None]),
            vec![converged(0, TREE_A)],
            vec![published(0, TREE_A)],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Ok(ClosureDecision::NextMember {
                ticket_index: 1,
                member_id: "SALSA-T-1".to_owned()
            })
        );
    }

    #[test]
    fn all_members_complete() {
        let facts = facts(
            members(&[None, Some("quality-gate")]),
            vec![converged(0, TREE_A), converged(1, TREE_B)],
            vec![published(0, TREE_A), published(1, TREE_B)],
            vec![release(1, "quality-gate", TREE_B)],
        );
        assert_eq!(derive(&facts), Ok(ClosureDecision::Complete));
    }

    #[test]
    fn accepted_but_unpublished_member_parks() {
        let facts = facts(
            members(&[None, None]),
            vec![converged(0, TREE_A)],
            vec![],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Ok(ClosureDecision::PublicationParked {
                ticket_index: 0,
                member_id: "SALSA-T-0".to_owned(),
                execution_request_id: exec_id(0),
                result_tree_digest: TREE_A.to_owned()
            })
        );
    }

    #[test]
    fn publication_for_a_different_execution_request_does_not_unblock() {
        // A ledger row keyed by some other request id is ignored: the
        // member's own publication is still missing, so it parks.
        let facts = facts(
            members(&[None]),
            vec![converged(0, TREE_A)],
            vec![PublicationFact {
                request_id: exec_id(99),
                result_tree_digest: TREE_A.to_owned(),
            }],
            vec![],
        );
        assert!(matches!(
            derive(&facts),
            Ok(ClosureDecision::PublicationParked { .. })
        ));
    }

    #[test]
    fn publication_with_wrong_result_tree_digest_refuses() {
        let facts = facts(
            members(&[None]),
            vec![converged(0, TREE_A)],
            vec![published(0, TREE_B)],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Err(ClosureRefusal::PublicationConflict {
                ticket_index: 0,
                execution_request_id: exec_id(0),
                ledger_digest: TREE_B.to_owned(),
                result_tree_digest: TREE_A.to_owned()
            })
        );
    }

    fn escalated(index: u32, request: u8, disposition: EscalationDisposition) -> MemberExecution {
        MemberExecution {
            request_id: exec_id(request),
            ticket_index: index,
            asserted_plan_digest: PLAN_DIGEST.to_owned(),
            outcome: Some(MemberOutcome::Escalated {
                gate: "code".to_owned(),
                disposition,
            }),
        }
    }

    #[test]
    fn escalated_member_parks_whatever_its_disposition() {
        for disposition in [
            EscalationDisposition::Unresolved,
            EscalationDisposition::Accepted,
            EscalationDisposition::Rejected,
        ] {
            let facts = facts(
                members(&[None, None]),
                vec![escalated(0, 0, disposition)],
                vec![],
                vec![],
            );
            assert_eq!(
                derive(&facts),
                Ok(ClosureDecision::EscalationParked {
                    ticket_index: 0,
                    member_id: "SALSA-T-0".to_owned(),
                    execution_request_id: exec_id(0),
                    gate: "code".to_owned(),
                    disposition,
                }),
                "a {} escalation must park, never auto-advance",
                disposition.as_str()
            );
        }
    }

    /// Gap #62 supersession: a dead (reject-disposed) escalation plus one
    /// live re-arm entry is NOT duplicate lineage; the live entry governs
    /// the member through every state (in-doubt, converged, escalated).
    #[test]
    fn rejected_escalation_is_superseded_by_one_live_retry() {
        // Retry in flight: the member is in-doubt on the retry's id.
        let in_flight = facts(
            members(&[None]),
            vec![
                escalated(0, 0, EscalationDisposition::Rejected),
                MemberExecution {
                    request_id: exec_id(9),
                    ticket_index: 0,
                    asserted_plan_digest: PLAN_DIGEST.to_owned(),
                    outcome: None,
                },
            ],
            vec![],
            vec![],
        );
        assert_eq!(
            derive(&in_flight),
            Ok(ClosureDecision::InDoubt {
                ticket_index: 0,
                member_id: "SALSA-T-0".to_owned(),
                execution_request_id: exec_id(9)
            })
        );
        // Retry converged and published: the plan advances past the member.
        let mut retry = converged(0, TREE_A);
        retry.request_id = exec_id(9);
        let advanced = facts(
            members(&[None, None]),
            vec![escalated(0, 0, EscalationDisposition::Rejected), retry],
            vec![PublicationFact {
                request_id: exec_id(9),
                result_tree_digest: TREE_A.to_owned(),
            }],
            vec![],
        );
        assert_eq!(
            derive(&advanced),
            Ok(ClosureDecision::NextMember {
                ticket_index: 1,
                member_id: "SALSA-T-1".to_owned()
            })
        );
    }

    /// A chain of dead retries parks on the LATEST dead execution, the
    /// identity the next re-arm derives its idempotency from.
    #[test]
    fn latest_dead_execution_governs_when_no_live_entry_exists() {
        let facts = facts(
            members(&[None]),
            vec![
                escalated(0, 0, EscalationDisposition::Rejected),
                escalated(0, 9, EscalationDisposition::Rejected),
            ],
            vec![],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Ok(ClosureDecision::EscalationParked {
                ticket_index: 0,
                member_id: "SALSA-T-0".to_owned(),
                execution_request_id: exec_id(9),
                gate: "code".to_owned(),
                disposition: EscalationDisposition::Rejected,
            })
        );
    }

    /// Only REJECTED dispositions supersede: an accepted or unresolved
    /// escalation alongside a second entry is still duplicate lineage.
    #[test]
    fn non_rejected_escalation_with_second_entry_is_duplicate_lineage() {
        for disposition in [
            EscalationDisposition::Unresolved,
            EscalationDisposition::Accepted,
        ] {
            let mut second = converged(0, TREE_A);
            second.request_id = exec_id(9);
            let facts = facts(
                members(&[None]),
                vec![escalated(0, 0, disposition), second],
                vec![],
                vec![],
            );
            assert_eq!(
                derive(&facts),
                Err(ClosureRefusal::DuplicateLineage {
                    ticket_index: 0,
                    execution_request_ids: vec![exec_id(0), exec_id(9)],
                }),
                "a {} escalation must not be superseded",
                disposition.as_str()
            );
        }
    }

    /// Two live entries refuse even when dead entries also exist.
    #[test]
    fn two_live_retries_of_one_dead_execution_refuse() {
        let mut second = converged(0, TREE_A);
        second.request_id = exec_id(9);
        let mut third = converged(0, TREE_A);
        third.request_id = exec_id(10);
        let facts = facts(
            members(&[None]),
            vec![
                escalated(0, 0, EscalationDisposition::Rejected),
                second,
                third,
            ],
            vec![],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Err(ClosureRefusal::DuplicateLineage {
                ticket_index: 0,
                execution_request_ids: vec![exec_id(9), exec_id(10)],
            })
        );
    }

    #[test]
    fn consumption_with_no_terminal_is_in_doubt() {
        let facts = facts(
            members(&[None]),
            vec![MemberExecution {
                request_id: exec_id(0),
                ticket_index: 0,
                asserted_plan_digest: PLAN_DIGEST.to_owned(),
                outcome: None,
            }],
            vec![],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Ok(ClosureDecision::InDoubt {
                ticket_index: 0,
                member_id: "SALSA-T-0".to_owned(),
                execution_request_id: exec_id(0)
            })
        );
    }

    #[test]
    fn gate_parks_despite_publication() {
        let facts = facts(
            members(&[Some("quality-gate")]),
            vec![converged(0, TREE_A)],
            vec![published(0, TREE_A)],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Ok(ClosureDecision::GateParked {
                ticket_index: 0,
                member_id: "SALSA-T-0".to_owned(),
                gate: "quality-gate".to_owned(),
                execution_request_id: exec_id(0),
                result_tree_digest: TREE_A.to_owned(),
                expected_consumer_key: gate_go_consumer_key(
                    &planning_id(),
                    0,
                    "quality-gate",
                    TREE_A
                ),
            })
        );
    }

    #[test]
    fn consumed_gate_approval_resumes_only_when_publication_is_also_complete() {
        // Gate narration exists but the member is unpublished: publication
        // remains the first barrier, so it parks on publication.
        let facts = facts(
            members(&[Some("quality-gate")]),
            vec![converged(0, TREE_A)],
            vec![],
            vec![release(0, "quality-gate", TREE_A)],
        );
        assert!(matches!(
            derive(&facts),
            Ok(ClosureDecision::PublicationParked { .. })
        ));
    }

    #[test]
    fn mismatched_gate_release_does_not_resume() {
        // Wrong digest, wrong gate, or wrong consumer key: each fails the
        // exact-match predicate and the member stays gate-parked.
        let wrong_digest = release(0, "quality-gate", TREE_B);
        let wrong_gate = release(0, "other-gate", TREE_A);
        let mut wrong_key = release(0, "quality-gate", TREE_A);
        wrong_key.consumer_key = "gate-go:mangled".to_owned();
        for bad in [wrong_digest, wrong_gate, wrong_key] {
            let facts = facts(
                members(&[Some("quality-gate")]),
                vec![converged(0, TREE_A)],
                vec![published(0, TREE_A)],
                vec![bad],
            );
            assert!(
                matches!(derive(&facts), Ok(ClosureDecision::GateParked { .. })),
                "a mismatched release must not resume"
            );
        }
    }

    #[test]
    fn released_gate_selects_the_next_member() {
        let facts = facts(
            members(&[Some("quality-gate"), None]),
            vec![converged(0, TREE_A)],
            vec![published(0, TREE_A)],
            vec![release(0, "quality-gate", TREE_A)],
        );
        assert_eq!(
            derive(&facts),
            Ok(ClosureDecision::NextMember {
                ticket_index: 1,
                member_id: "SALSA-T-1".to_owned()
            })
        );
    }

    #[test]
    fn duplicate_lineage_refuses() {
        let mut second = converged(0, TREE_A);
        second.request_id = exec_id(9);
        let facts = facts(
            members(&[None]),
            vec![converged(0, TREE_A), second],
            vec![],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Err(ClosureRefusal::DuplicateLineage {
                ticket_index: 0,
                execution_request_ids: vec![exec_id(0), exec_id(9)],
            })
        );
    }

    #[test]
    fn lineage_gap_refuses() {
        let facts = facts(
            members(&[None, None, None]),
            vec![converged(2, TREE_A)],
            vec![],
            vec![],
        );
        assert_eq!(
            derive(&facts),
            Err(ClosureRefusal::LineageGap {
                missing_index: 0,
                later_index: 2
            })
        );
    }

    #[test]
    fn lineage_digest_mismatch_refuses() {
        let mut execution = converged(0, TREE_A);
        execution.asserted_plan_digest = TREE_B.to_owned();
        let facts = facts(members(&[None]), vec![execution], vec![], vec![]);
        assert!(matches!(
            derive(&facts),
            Err(ClosureRefusal::LineageDigestMismatch { .. })
        ));
    }

    #[test]
    fn lineage_index_out_of_range_refuses() {
        let facts = facts(members(&[None]), vec![converged(1, TREE_A)], vec![], vec![]);
        assert!(matches!(
            derive(&facts),
            Err(ClosureRefusal::LineageIndexOutOfRange { .. })
        ));
    }

    #[test]
    fn empty_member_list_refuses() {
        let facts = facts(vec![], vec![], vec![], vec![]);
        assert_eq!(derive(&facts), Err(ClosureRefusal::NoMembers));
    }

    #[test]
    fn execution_consumer_key_round_trips() {
        let request = super::super::ExecutionRequest {
            request_id: exec_id(7),
            planning_request_id: planning_id(),
            approval_id: "a".to_owned(),
            asserted_plan_digest: PLAN_DIGEST.to_owned(),
            decomposition_digest: TREE_A.to_owned(),
            ticket_index: 3,
            parent_ticket_id: "SALSA-T".to_owned(),
            target_refs: vec![],
            retry_of: None,
            retry_measures: Vec::new(),
        };
        let parsed = parse_execution_consumer_key(&request.consumer_key()).unwrap();
        assert_eq!(parsed.execution_request_id, exec_id(7));
        assert_eq!(parsed.planning_request_id, planning_id());
        assert_eq!(parsed.ticket_index, 3);
        assert_eq!(parsed.asserted_plan_digest, PLAN_DIGEST);
    }

    #[test]
    fn non_execution_keys_do_not_parse() {
        for key in [
            "gate-go:x:0:g:sha256:abc",
            "execution:not-a-uuid",
            "execution:",
            "",
            "execution:01900000-0000-7000-8000-0000000000ff:01900000-0000-7000-8000-00000000aaaa:3:sha256:short",
        ] {
            assert_eq!(parse_execution_consumer_key(key), None, "{key:?}");
        }
    }

    #[test]
    fn gate_go_key_is_deterministic_and_disjoint_from_dispatch_keys() {
        let key = gate_go_consumer_key(&planning_id(), 2, "quality-gate", TREE_A);
        assert_eq!(
            key,
            format!("gate-go:{}:2:quality-gate:{TREE_A}", planning_id())
        );
        assert!(parse_execution_consumer_key(&key).is_none());
    }
}
