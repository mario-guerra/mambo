//! Policy auto-approval of converged plans (risk-tiers.v0).
//!
//! The policy of record, `docs/policies/risk-tiers.md` (cited by envelopes
//! as `risk-tiers.v0`), states that plan approval is Auto for tiers T0, T1,
//! and T2 and human-only for T3, and that no workflow hardcodes a
//! human-in-the-loop step. This module is the enforcement point: when the
//! plan watch observes a converged (pending) planning terminal, the policy
//! engine grants the digest-bound plan approval attributed to
//! [`policy::POLICY_PRINCIPAL`] through the exact reserve-and-grant path a
//! human approval takes (`approve_plan_inner`), dispatches execution, and
//! chains eligible members until a disposition that needs a human:
//! publication (an accountable operator verb), a declared member gate
//! (SALSA-3-24), or an escalation. T3 plans park pending exactly as before,
//! awaiting an accountable human `mambo approve plan`.

use std::process::ExitCode;

use approvals::{ApprovalState, Approvals};
use contracts::{PolicyDecisionValue, RiskTier};
use evidence::EvidenceStore;
use identity::IdentityPolicy;
use orchestration::execution::closure::{self, ClosureDecision};
use policy::{POLICY_PRINCIPAL, POLICY_VERSION, plan_approval_decision};
use uuid::Uuid;

use crate::{
    CommandFailure, approve_plan_inner, execute, identity_check, parse_request_records, plan,
};

/// One policy step over a pending plan: the tier-driven approval decision
/// plus, on the auto path, the resulting dispatch or parked disposition.
pub(crate) enum AutoStep {
    /// risk-tiers.v0 requires a human: the plan stays parked pending.
    AwaitingHuman { tier: RiskTier },
    /// The policy principal granted the digest-bound approval (or an
    /// existing reserved grant was reconciled) and the next eligible member
    /// was dispatched to the execution ingress.
    Dispatched {
        tier: RiskTier,
        execution_request_id: Uuid,
        member_id: String,
        ticket_index: u32,
    },
    /// The sequencer refuses further dispatch: publication, member gate,
    /// escalation, in-doubt, or completion. Rendered by
    /// [`execute::render_non_eligible`].
    Parked { decision: ClosureDecision },
}

/// The risk tier of the request's latest evidence record. Consumption
/// narrations preserve the newest policy block, so a mid-flight raise
/// (tiers are never lowered) is always visible here.
pub(crate) async fn current_tier(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<RiskTier, CommandFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_request_records(&records).map_err(CommandFailure::new)?;
    let latest = history.last().expect("non-empty history has a last record");
    Ok(latest.envelope.risk_tier())
}

/// Applies risk-tiers.v0 to one pending plan and, when the decision is
/// Auto, performs exactly one approve-and-dispatch step through the same
/// machinery a human-driven `mambo approve plan` and `mambo execute` use.
///
/// The decision reads the latest record's tier, so a raised tier governs.
/// Idempotent across retries: an existing reserved approval bound to the
/// same gate and plan digest is reused instead of minting a duplicate.
pub(crate) async fn auto_step(
    pool: &sqlx::PgPool,
    identity: &IdentityPolicy,
    ingress_url: Option<&str>,
    request_id: &str,
) -> Result<AutoStep, CommandFailure> {
    let tier = current_tier(pool, request_id).await?;
    if plan_approval_decision(tier) == PolicyDecisionValue::HumanApprovalRequired {
        return Ok(AutoStep::AwaitingHuman { tier });
    }

    let context = execute::assemble_plan_facts(pool, request_id).await?;
    let (ticket_index, member_id) = match closure::derive(&context.facts) {
        Ok(ClosureDecision::NextMember {
            ticket_index,
            member_id,
        }) => (ticket_index, member_id),
        Ok(decision) => return Ok(AutoStep::Parked { decision }),
        Err(refusal) => return Err(CommandFailure::new(format!("invalid lineage: {refusal}"))),
    };

    let Some(ingress_url) = ingress_url else {
        return Err(CommandFailure::new(format!(
            "{} must be set to dispatch execution",
            execute::INGRESS_URL_ENV
        )));
    };

    // Reconcile before granting: a reserved approval already bound to the
    // dispatch gate and this plan digest (from a prior interrupted step or
    // an earlier human grant) is consumed by the dispatch below; minting a
    // second one would make selection ambiguous.
    let rows = Approvals::new(pool.clone())
        .for_request(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let already_reserved = rows.iter().any(|row| {
        row.state == ApprovalState::Reserved
            && row.gate == crate::PLAN_APPROVAL_GATE
            && row.approved_digest == context.facts.plan_digest
    });
    if !already_reserved {
        approve_plan_inner(pool, identity, request_id, POLICY_PRINCIPAL, false, None).await?;
    }

    let execution_request_id = execute::execute_inner(pool, ingress_url, request_id).await?;
    Ok(AutoStep::Dispatched {
        tier,
        execution_request_id,
        member_id,
        ticket_index,
    })
}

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

/// Drives a pending plan after its watch reached the converged terminal:
/// prints the policy transition, then on the auto path chains every
/// eligible member to completion, watching each execution to its terminal.
/// Stops at terminal acceptance of the whole plan, a legitimate escalation,
/// or any disposition that policy leaves to a human (publication, member
/// gates, T3 approval).
pub(crate) async fn drive_pending_plan(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<ExitCode, String> {
    let identity = identity_check::load_repository_policy()?;
    let ingress_url = std::env::var(execute::INGRESS_URL_ENV).ok();
    let mut first = true;
    loop {
        let step = auto_step(pool, &identity, ingress_url.as_deref(), request_id)
            .await
            .map_err(|failure| failure.message)?;
        let (execution_request_id, dispatched_line) = match step {
            AutoStep::AwaitingHuman { tier } => {
                println!("{}", awaiting_human_line(tier, request_id));
                return Ok(ExitCode::SUCCESS);
            }
            AutoStep::Parked { decision } => {
                println!("{}", execute::render_non_eligible(&decision));
                return Ok(parked_exit_code(&decision));
            }
            AutoStep::Dispatched {
                tier,
                execution_request_id,
                member_id,
                ticket_index,
            } => {
                let line = if first {
                    converged_auto_line(tier)
                } else {
                    member_auto_line(tier, &member_id, ticket_index)
                };
                first = false;
                (execution_request_id, line)
            }
        };
        println!("{dispatched_line}");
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
/// and in-doubt members are failures demanding attention.
fn parked_exit_code(decision: &ClosureDecision) -> ExitCode {
    match decision {
        ClosureDecision::Complete
        | ClosureDecision::PublicationParked { .. }
        | ClosureDecision::GateParked { .. } => ExitCode::SUCCESS,
        ClosureDecision::EscalationParked { .. } | ClosureDecision::InDoubt { .. } => {
            ExitCode::FAILURE
        }
        ClosureDecision::NextMember { .. } => {
            unreachable!("an eligible member is dispatched, never parked")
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
