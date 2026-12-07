//! Budget-stop checkpoints (MAMBO-6-04).
//!
//! When a budget liquidation stops a probabilistic stage, the workspace's
//! work-in-progress is preserved as an explicitly-marked checkpoint commit
//! and pushed to a `checkpoint/<request-id>` branch in the source
//! repository — never to `main`, and never as anything evidence treats as
//! attested output: no artifact, verdict, or evidence record derives from
//! a checkpoint commit. The checkpoint reference rides the stage-failure
//! defect detail as a stable note; the MAMBO-6-03 budget re-arm parses the
//! note back out and the retried take's code stage resumes over the
//! checkpoint instead of rebuilding from the fresh base.
//!
//! This module owns both sides of that contract: the note grammar
//! (format + parse) and the preserve/resume git mechanics.

use crate::gitops::{self, GitOpsError};
use std::path::Path;

/// Branch namespace for budget-stop checkpoints. Branches under this
/// prefix are plain branches to every other subsystem — publication, kill
/// settlement, and workspace claims never treat them specially.
pub const CHECKPOINT_BRANCH_PREFIX: &str = "checkpoint/";

/// Marker introducing the machine-parseable checkpoint note inside the
/// free-form escalation detail.
pub const CHECKPOINT_NOTE_MARKER: &str = "budget-stop checkpoint ";

/// The fixed note a clean-workspace budget stop records instead of a
/// checkpoint reference (MAMBO-6-04 AC5).
pub const NO_CHECKPOINT_NOTE: &str =
    "no budget-stop checkpoint: the workspace held no work-in-progress beyond the stage baseline";

/// Identity used for checkpoint commits: clearly the factory runner,
/// never a person and never the agent.
const CHECKPOINT_COMMITTER_NAME: &str = "mambo-stage-runner";
const CHECKPOINT_COMMITTER_EMAIL: &str = "stage-runner@mambo.invalid";

/// The checkpoint branch for one execution take.
#[must_use]
pub fn checkpoint_branch(request_id: &str) -> String {
    format!("{CHECKPOINT_BRANCH_PREFIX}{request_id}")
}

/// The unambiguous checkpoint commit subject (MAMBO-6-04 §2.1): the
/// `checkpoint(<stage>): budget stop` prefix is the hard marker that keeps
/// a checkpoint from ever being confused with attested stage output.
#[must_use]
pub fn checkpoint_subject(stage: &str, reason: &str) -> String {
    format!("checkpoint({stage}): budget stop ({reason}) — work-in-progress, not attested output")
}

/// The machine-parseable note carried in the escalation defect detail.
#[must_use]
pub fn checkpoint_note(sha: &str, branch: &str) -> String {
    format!("{CHECKPOINT_NOTE_MARKER}{sha} on branch {branch}")
}

/// A checkpoint reference parsed back out of free-form escalation text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointRef {
    pub sha: String,
    pub branch: String,
}

/// Parse a [`checkpoint_note`] out of free-form text (a stage-failure
/// defect). Fail-closed: anything that does not carry a full 40-hex commit
/// id followed by `on branch <branch>` parses as no checkpoint.
#[must_use]
pub fn parse_checkpoint_note(text: &str) -> Option<CheckpointRef> {
    let start = text.find(CHECKPOINT_NOTE_MARKER)?;
    let rest = &text[start + CHECKPOINT_NOTE_MARKER.len()..];
    let mut words = rest.split_whitespace();
    let sha = words.next()?;
    if !is_full_commit_id(sha) {
        return None;
    }
    if words.next()? != "on" || words.next()? != "branch" {
        return None;
    }
    let branch = words.next()?.trim_end_matches([';', ',', '.']);
    if branch.is_empty() {
        return None;
    }
    Some(CheckpointRef {
        sha: sha.to_owned(),
        branch: branch.to_owned(),
    })
}

fn is_full_commit_id(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A checkpoint that was committed and pushed to the source repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedCheckpoint {
    pub sha: String,
    pub branch: String,
}

/// Preserve the workspace's work-in-progress as a marked checkpoint commit
/// pushed to `branch` on `origin` (the local source repository the
/// workspace was cloned from).
///
/// - Dirty worktree entries outside the runner-owned `excluded_top_level`
///   directories are committed under the marked [`checkpoint_subject`].
/// - A clean worktree whose `HEAD` already advanced past `baseline` (the
///   agent committed, then died) gets an empty marked commit on top, so
///   the checkpoint ref is always an explicitly-labeled commit.
/// - A clean worktree still at `baseline` has nothing to preserve:
///   `Ok(None)`.
pub fn preserve(
    workspace: &Path,
    stage: &str,
    branch: &str,
    baseline: &str,
    reason: &str,
    excluded_top_level: &[&str],
) -> Result<Option<SavedCheckpoint>, GitOpsError> {
    let mutations = gitops::worktree_mutations(workspace, excluded_top_level)?;
    let head = gitops::rev_parse_head(workspace)?;
    if mutations.is_empty() && head == baseline {
        return Ok(None);
    }
    let mut add: Vec<String> = vec![
        "add".to_owned(),
        "--all".to_owned(),
        "--".to_owned(),
        ".".to_owned(),
    ];
    for excluded in excluded_top_level {
        add.push(format!(":(exclude){excluded}"));
    }
    let add_args: Vec<&str> = add.iter().map(String::as_str).collect();
    gitops::run_git(workspace, &add_args)?;
    let subject = checkpoint_subject(stage, reason);
    gitops::run_git(
        workspace,
        &[
            "-c",
            &format!("user.name={CHECKPOINT_COMMITTER_NAME}"),
            "-c",
            &format!("user.email={CHECKPOINT_COMMITTER_EMAIL}"),
            "commit",
            "--quiet",
            "--no-verify",
            "--allow-empty",
            "-m",
            &subject,
        ],
    )?;
    let sha = gitops::rev_parse_head(workspace)?;
    gitops::run_git(
        workspace,
        &[
            "push",
            "--quiet",
            "--force",
            "origin",
            &format!("HEAD:refs/heads/{branch}"),
        ],
    )?;
    Ok(Some(SavedCheckpoint {
        sha,
        branch: branch.to_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn note_round_trips_through_parse() {
        let branch = checkpoint_branch("0199c0de-0000-7000-8000-000000000001");
        let note = checkpoint_note(SHA, &branch);
        let detail = format!("stage-failure (BudgetTurnCap): agent exited with 1: boom; {note}");
        let parsed = parse_checkpoint_note(&detail).expect("note parses");
        assert_eq!(parsed.sha, SHA);
        assert_eq!(parsed.branch, branch);
    }

    #[test]
    fn note_parses_with_trailing_punctuation_and_text() {
        let note = checkpoint_note(SHA, "checkpoint/abc");
        let detail = format!("{note}; cleanup also failed");
        let parsed = parse_checkpoint_note(&detail).expect("note parses");
        assert_eq!(parsed.branch, "checkpoint/abc");
    }

    #[test]
    fn malformed_notes_parse_as_no_checkpoint() {
        for text in [
            "no budget-stop checkpoint: the workspace held no work-in-progress",
            "budget-stop checkpoint deadbeef on branch checkpoint/x", // short sha
            &format!("budget-stop checkpoint {SHA} on twig checkpoint/x"),
            &format!("budget-stop checkpoint {SHA} on branch"),
            "something else entirely",
        ] {
            assert_eq!(parse_checkpoint_note(text), None, "{text}");
        }
    }

    #[test]
    fn subject_carries_the_unambiguous_marker_prefix() {
        let subject = checkpoint_subject("code", "BudgetTurnCap");
        assert!(subject.starts_with("checkpoint(code): budget stop"));
        assert!(subject.contains("not attested output"));
    }
}
