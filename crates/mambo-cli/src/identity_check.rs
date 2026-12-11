//! Identity policy loading and the `mambo check consistency` identity
//! section (SALSA-2-06 N2/N4a).
//!
//! The policy is loaded from exactly `<repo-root>/config/identity.v1.toml`,
//! where the repository root comes from `git rev-parse --show-toplevel` in
//! the current working directory. There are no fallbacks — no environment
//! variable, no relative path, no parent-directory scan; outside a git
//! worktree every identity-enforced command fails before touching any
//! store.
//!
//! The checker never trusts a recorded action claim: it reconstructs the
//! action each historical grant exercised from the evidence chronology
//! (N4a) and validates it against the loaded grants. `state_changed_by`
//! is identity-validated only on revoked rows; on consumed rows it is the
//! durable consumer key, never a principal.

use std::path::{Path, PathBuf};

use contracts::{OutcomeStatus, StageRecordV1};
use identity::{Action, IdentityPolicy};
use serde::Serialize;

use crate::{LatestEnvelope, RequestRecord, validate_disposition_linkage};

/// The single, non-negotiable repository location of the identity config.
const IDENTITY_CONFIG_RELATIVE_PATH: &str = "config/identity.v1.toml";

/// Resolves the canonicalized repository root containing `cwd` via
/// `git rev-parse --show-toplevel`. Fails when `cwd` is not inside a git
/// worktree — repository-pinned configuration has no fallback location.
pub fn repository_root(cwd: &Path) -> Result<PathBuf, String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|error| format!("git rev-parse --show-toplevel: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "repository config requires a git worktree (git rev-parse --show-toplevel failed: {})",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
        .canonicalize()
        .map_err(|error| format!("cannot resolve repository root: {error}"))
}

/// Resolves the identity config path for the repository containing `cwd`:
/// the repository root joined with `config/identity.v1.toml`.
fn repository_policy_path(cwd: &Path) -> Result<PathBuf, String> {
    Ok(repository_root(cwd)?.join(IDENTITY_CONFIG_RELATIVE_PATH))
}

/// Loads the repository identity policy fail-closed: any missing file,
/// parse error, or validation error refuses the calling command before it
/// touches any store.
pub fn load_repository_policy() -> Result<IdentityPolicy, String> {
    let cwd = std::env::current_dir()
        .map_err(|error| format!("cannot resolve current directory: {error}"))?;
    let path = repository_policy_path(&cwd)?;
    IdentityPolicy::load(&path).map_err(|error| format!("{}: {error}", path.display()))
}

/// The identity section of `mambo check consistency`. `issues` are
/// failures; `v0_actor_observations` are informational only — v0 records
/// predate actor attribution and are never identity findings.
#[derive(Debug, Serialize)]
pub(crate) struct IdentityReport {
    pub issues: Vec<String>,
    pub v0_actor_observations: Vec<String>,
}

impl IdentityReport {
    pub(crate) fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }
}

/// The v1/v2 stage list of a record (v0 stages carry no actor and are
/// handled through the informational v0 scan instead).
fn stages_v1(envelope: &LatestEnvelope) -> &[StageRecordV1] {
    match envelope {
        LatestEnvelope::V0(_) => &[],
        LatestEnvelope::V1(envelope) => &envelope.stages,
        LatestEnvelope::V2(envelope) => &envelope.stages,
        // Program stage records use their own vocabulary
        // (`ProgramStageRecord`); the program workflow's identity rules are
        // enforced at append time, not by this v1/v2 stage scan.
        LatestEnvelope::Program(_) => &[],
    }
}

/// N4a grant-action reconstruction from chronology, never from a recorded
/// claim: the record immediately preceding a grant determines the action
/// it exercised. A grant with no reconstructible lawful path is a
/// chronology failure — it is never softened into an ordinary approval.
fn reconstruct_grant_action(history: &[RequestRecord], index: usize) -> Result<Action, String> {
    let seq = history[index].seq;
    if index == 0 {
        return Err(format!(
            "grant evidence at seq {seq} is the first record of the request; there is no \
             preceding plan it could approve"
        ));
    }
    let previous_index = index - 1;
    let previous = &history[previous_index];
    if previous.envelope.disposition().is_some() {
        return match validate_disposition_linkage(history, previous_index) {
            Err(error) => Err(format!(
                "grant evidence at seq {seq} follows an invalid disposition resolution: {error}"
            )),
            Ok(_) => match previous.envelope.outcome_status() {
                OutcomeStatus::Accepted => Ok(Action::ResolveEscalation),
                other => Err(format!(
                    "grant evidence at seq {seq} follows a disposition resolution with outcome \
                     {}; only an accepted resolution authorizes a grant",
                    other.as_str()
                )),
            },
        };
    }
    match previous.envelope.outcome_status() {
        OutcomeStatus::Pending => Ok(Action::Approve),
        OutcomeStatus::Escalated => Err(format!(
            "grant evidence at seq {seq} follows a bare escalation at seq {} without a valid \
             accepted disposition resolution",
            previous.seq
        )),
        other => Err(format!(
            "grant evidence at seq {seq} follows a record with outcome {}; the exercised \
             approval action cannot be reconstructed",
            other.as_str()
        )),
    }
}

/// Computes the identity findings for one request: declared-principal
/// checks on every v1/v2 accountable actor and approver, N4a
/// chronology-reconstructed grant-action validation, producer
/// self-approval detection across the whole history, and approval-row
/// transition-actor validation.
pub(crate) fn identity_report(
    policy: &IdentityPolicy,
    history: &[RequestRecord],
    rows: &[approvals::ApprovalRow],
) -> IdentityReport {
    let mut issues = Vec::new();
    let mut v0_actor_observations = Vec::new();
    for (index, record) in history.iter().enumerate() {
        // v0 actors are informational only: the records predate actor
        // attribution and are never identity findings.
        if let LatestEnvelope::V0(envelope) = &record.envelope {
            for approval in envelope
                .decisions
                .iter()
                .flat_map(|decisions| decisions.approvals.iter().flatten())
            {
                v0_actor_observations.push(format!(
                    "seq {}: v0 approval by {} predates identity enforcement (informational)",
                    record.seq, approval.approver
                ));
            }
        }
        // Every recorded v1/v2 accountable actor must be a declared
        // principal. Identity rules bind on `accountable`, never performer.
        for stage in stages_v1(&record.envelope) {
            if let Some(actor) = &stage.actor
                && !policy.is_declared(&actor.accountable)
            {
                issues.push(format!(
                    "seq {}: stage {} accountable principal {} is not declared in \
                     {IDENTITY_CONFIG_RELATIVE_PATH} (rule principal_not_declared)",
                    record.seq,
                    stage.name.as_str(),
                    actor.accountable
                ));
            }
        }
        // Every grant entry: declared approver, chronology-reconstructed
        // action within the approver's grants, and no producer
        // self-approval anywhere in the history.
        for entry in record.envelope.approvals() {
            if !policy.is_declared(&entry.approver) {
                issues.push(format!(
                    "seq {}: approver {} is not declared in {IDENTITY_CONFIG_RELATIVE_PATH} \
                     (rule principal_not_declared)",
                    record.seq, entry.approver
                ));
            }
            match reconstruct_grant_action(history, index) {
                Err(issue) => issues.push(issue),
                Ok(action) => {
                    if policy.is_declared(&entry.approver)
                        && !policy.is_granted(&entry.approver, action)
                    {
                        issues.push(format!(
                            "seq {}: approver {} exercised {action} without holding the grant \
                             (rule action_not_granted)",
                            record.seq, entry.approver
                        ));
                    }
                }
            }
            for producer in history {
                for stage in stages_v1(&producer.envelope) {
                    let produced_digest = stage
                        .artifacts
                        .iter()
                        .flatten()
                        .any(|digest| digest == &entry.approved_digest);
                    if produced_digest
                        && let Some(actor) = &stage.actor
                        && actor.accountable == entry.approver
                    {
                        issues.push(format!(
                            "seq {}: approver {} of digest {} is the accountable actor of \
                             stage {} (seq {}) that produced it (rule producer_self_approval)",
                            record.seq,
                            entry.approver,
                            entry.approved_digest,
                            stage.name.as_str(),
                            producer.seq
                        ));
                    }
                }
            }
        }
    }
    for row in rows {
        if !policy.is_declared(&row.approver) {
            issues.push(format!(
                "approval {}: approver {} is not declared in {IDENTITY_CONFIG_RELATIVE_PATH} \
                 (rule principal_not_declared)",
                row.approval_id, row.approver
            ));
        }
        match row.state {
            approvals::ApprovalState::Reserved => {}
            // `state_changed_by` is a principal only on revoked rows: the
            // revoker must be declared and hold the revoke grant.
            approvals::ApprovalState::Revoked => match row.state_changed_by.as_deref() {
                None => issues.push(format!(
                    "approval {}: revoked without a recorded revoking principal",
                    row.approval_id
                )),
                Some(by) => {
                    if !policy.is_declared(by) {
                        issues.push(format!(
                            "approval {}: revoking principal {by} is not declared in \
                             {IDENTITY_CONFIG_RELATIVE_PATH} (rule principal_not_declared)",
                            row.approval_id
                        ));
                    } else if !policy.is_granted(by, Action::Revoke) {
                        issues.push(format!(
                            "approval {}: revoking principal {by} exercised revoke without \
                             holding the grant (rule action_not_granted)",
                            row.approval_id
                        ));
                    }
                }
            },
            // On consumed rows `state_changed_by` is the durable consumer
            // key (`<request_id>/<stage>/<attempt>`), never a principal:
            // it must equal `consumer_key` and is never identity-validated.
            approvals::ApprovalState::Consumed => {
                if row.state_changed_by != row.consumer_key {
                    issues.push(format!(
                        "approval {}: consumed but state_changed_by {:?} does not equal the \
                         durable consumer key {:?}",
                        row.approval_id, row.state_changed_by, row.consumer_key
                    ));
                }
            }
        }
    }
    IdentityReport {
        issues,
        v0_actor_observations,
    }
}

#[cfg(test)]
mod tests {
    use super::repository_policy_path;

    #[test]
    fn repository_policy_path_resolves_this_worktree_config() {
        let path =
            repository_policy_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(path.ends_with("config/identity.v1.toml"));
        assert!(path.is_absolute());
        assert!(path.exists(), "{} must exist", path.display());
    }
}
