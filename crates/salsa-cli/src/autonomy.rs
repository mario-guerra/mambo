//! Observer of policy-driven plan autonomy (risk-tiers.v0, MAMBO-5-03).
//!
//! The policy of record, `docs/policies/risk-tiers.md` (cited by envelopes
//! as `risk-tiers.v0`), states that plan approval is Auto for tiers T0, T1,
//! and T2 and human-only for T3, and that no workflow hardcodes a
//! human-in-the-loop step. Since MAMBO-5-03 (gap #75) the enforcement
//! point is server-side: the planning workflow's pending terminal runs the
//! shared driver in [`orchestration::autonomy`], which grants the
//! digest-bound plan approval attributed to `policy::POLICY_PRINCIPAL`
//! and dispatches each eligible member with no client attached. The watch
//! loop here is a pure observer for T0-T2: it derives the same
//! deterministic execution identities from durable records, renders the
//! legible transition lines, and watches each execution to its terminal —
//! it never grants or dispatches. T3 plans park pending exactly as
//! before, awaiting an accountable human `mambo approve plan`.

use std::process::ExitCode;

use contracts::{PolicyDecisionValue, RiskTier};
use evidence::EvidenceStore;
use orchestration::{
    autonomy::{assemble_plan_facts, current_tier, member_execution_request_id},
    execution::closure::{self, ClosureDecision},
};
use policy::{POLICY_VERSION, plan_approval_decision};

use crate::{execute, plan};

/// The legible transition line for the first auto-approved dispatch.
fn converged_auto_line(tier: RiskTier) -> String {
    format!(
        "plan converged; policy auto-approval granted (tier {}, policy {POLICY_VERSION}); \
         execution dispatched",
        tier.as_str()
    )
}

/// The legible transition line for a T3 plan parked pending.
fn awaiting_human_line(tier: RiskTier, request_id: &str) -> String {
    format!(
        "plan converged; awaiting human approval: run mambo approve plan {request_id} \
         --approver <principal> (tier {} requires an accountable human per {POLICY_VERSION})",
        tier.as_str()
    )
}

/// The legible transition line for each subsequent chained member.
fn member_auto_line(tier: RiskTier, member_id: &str, ticket_index: u32) -> String {
    format!(
        "policy auto-approval granted (tier {}, policy {POLICY_VERSION}); member {member_id} \
         (index {ticket_index}) dispatched",
        tier.as_str()
    )
}

/// Observes a pending plan after its watch reached the converged terminal.
/// T3 prints the awaiting-human line and returns, exactly as before. For
/// T0-T2 the server-side driver owns granting and dispatch; this loop
/// derives the same deterministic execution request id the driver
/// converges on, prints the policy transition lines, and watches each
/// execution to its terminal. Stops at terminal acceptance of the whole
/// plan, a legitimate escalation, or any disposition that policy leaves
/// to a human (publication, member gates, T3 approval).
pub(crate) async fn observe_pending_plan(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<ExitCode, String> {
    let tier = current_tier(pool, request_id)
        .await
        .map_err(|failure| failure.message)?;
    if plan_approval_decision(tier) == PolicyDecisionValue::HumanApprovalRequired {
        println!("{}", awaiting_human_line(tier, request_id));
        return Ok(ExitCode::SUCCESS);
    }
    let mut first = true;
    loop {
        let context = assemble_plan_facts(pool, request_id)
            .await
            .map_err(|failure| failure.message)?;
        let decision = closure::derive(&context.facts)
            .map_err(|refusal| format!("invalid lineage: {refusal}"))?;
        let execution_request_id = match decision {
            ClosureDecision::NextMember {
                ticket_index,
                member_id,
            } => {
                // The driver's deterministic identity for this member: the
                // observer watches it without racing the server (or a
                // manual `mambo execute`) for the dispatch itself.
                let evidence = EvidenceStore::new(pool.clone());
                let id = member_execution_request_id(
                    &evidence,
                    context.planning_request_id,
                    ticket_index,
                    &context.facts.plan_digest,
                )
                .await
                .map_err(|failure| failure.message)?;
                let line = if first {
                    converged_auto_line(tier)
                } else {
                    member_auto_line(tier, &member_id, ticket_index)
                };
                println!("{line}");
                id
            }
            // A consumed dispatch without terminal evidence: the member is
            // mid-flight (the server drove it before this observer
            // attached) — watch that execution to its terminal.
            ClosureDecision::InDoubt {
                execution_request_id,
                ..
            } => execution_request_id,
            other => {
                println!("{}", execute::render_non_eligible(&other));
                return Ok(parked_exit_code(&other));
            }
        };
        first = false;
        let execution_id = execution_request_id.to_string();
        let (envelope, _seq) = plan::watch_terminal(pool, &execution_id).await?;
        let status = envelope["outcome"]["status"]
            .as_str()
            .unwrap_or("(unknown)");
        if status != "accepted" {
            // A non-accepted member execution (escalated, rejected,
            // abandoned) stops the chain with the standard failure lines;
            // the next invocation's sequencer refusal names the remedy.
            return Ok(plan::finish_watch(&envelope, &execution_id));
        }
    }
}

/// Exit codes for parked chain dispositions: human-owned next steps
/// (publication, member gate) and completion are successes; escalations
/// are failures demanding attention.
fn parked_exit_code(decision: &ClosureDecision) -> ExitCode {
    match decision {
        ClosureDecision::Complete
        | ClosureDecision::PublicationParked { .. }
        | ClosureDecision::GateParked { .. } => ExitCode::SUCCESS,
        ClosureDecision::EscalationParked { .. } => ExitCode::FAILURE,
        ClosureDecision::NextMember { .. } | ClosureDecision::InDoubt { .. } => {
            unreachable!("eligible and mid-flight members are watched, never parked")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RiskTier, awaiting_human_line, converged_auto_line, member_auto_line};

    /// The transition lines are operator-facing contract output: pinned
    /// verbatim so the watch stays legible and scriptable.
    #[test]
    fn transition_lines_are_pinned_verbatim() {
        assert_eq!(
            converged_auto_line(RiskTier::T0),
            "plan converged; policy auto-approval granted (tier T0, policy risk-tiers.v0); \
             execution dispatched"
        );
        assert_eq!(
            awaiting_human_line(RiskTier::T3, "req-7"),
            "plan converged; awaiting human approval: run mambo approve plan req-7 \
             --approver <principal> (tier T3 requires an accountable human per risk-tiers.v0)"
        );
        assert_eq!(
            member_auto_line(RiskTier::T2, "SALSA-X-02", 1),
            "policy auto-approval granted (tier T2, policy risk-tiers.v0); member SALSA-X-02 \
             (index 1) dispatched"
        );
    }
}
