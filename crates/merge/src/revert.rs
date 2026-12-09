//! Revert automation and the reversibility precondition.
//!
//! ADR-0011 decision 4 and `risk-tiers.v0`: the factory may only take
//! autonomously an action it can undo autonomously. An engine that merges
//! faster than it can unmerge is not an autonomy increase, it is a
//! latency increase on the incident.
//!
//! So reversibility is not a claim in a config file. [`self_check`]
//! performs a real merge and a real revert in a throwaway repository and
//! verifies the target tree returns, byte-for-byte, to what it was before
//! the merge. The evaluator receives the *result* of that check as an
//! input, which keeps the verdict pure while keeping the claim honest.
//! If the check fails, every cell falls back to mandatory human review.

use std::path::Path;

use gh::gitwork;
use serde::{Deserialize, Serialize};

/// The identity revert commits are authored by. The same pinned local
/// identity the local publication target uses, so a reverted history has
/// no human's name on a machine's act.
pub const REVERT_BOT_NAME: &str = "MAMBO Factory";
/// The email of [`REVERT_BOT_NAME`].
pub const REVERT_BOT_EMAIL: &str = "factory@mambo.invalid";

/// The named revert capability this build ships.
pub const CAPABILITY: &str = "local-merge-revert.v1";

/// Whether revert automation is available and demonstrably working.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertReadiness {
    /// The named capability that was checked.
    pub capability: String,
    /// Whether the capability demonstrated a working revert.
    pub ready: bool,
    /// Human- and machine-readable detail, recorded on the verdict.
    pub detail: String,
}

impl RevertReadiness {
    /// An unavailable or failing revert path. Parks every merge.
    #[must_use]
    pub fn unavailable(detail: impl Into<String>) -> Self {
        Self {
            capability: CAPABILITY.to_owned(),
            ready: false,
            detail: detail.into(),
        }
    }

    /// A ready capability, used by tests that are not exercising the
    /// self-check itself.
    #[must_use]
    pub fn ready_for_test() -> Self {
        Self {
            capability: CAPABILITY.to_owned(),
            ready: true,
            detail: "self-check passed".to_owned(),
        }
    }
}

/// Why a revert refused. Every variant leaves the target untouched.
#[derive(Debug)]
pub enum RevertError {
    /// A git invocation failed.
    Git(String),
    /// The merge commit is not the target branch's current head, so
    /// reverting it would silently discard everything merged after it.
    NotHead {
        /// The merge commit asked to be reverted.
        merge: String,
        /// What the target branch actually points at.
        head: String,
    },
    /// The commit named is not a merge commit this engine created.
    NotAMergeCommit(String),
    /// The revert ran but did not restore the pre-merge tree.
    TreeMismatch {
        /// The tree the target had before the merge.
        expected: String,
        /// The tree the revert produced.
        actual: String,
    },
    /// A temporary working directory could not be created.
    Workspace(String),
}

impl std::fmt::Display for RevertError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Git(detail) => write!(formatter, "git: {detail}"),
            Self::NotHead { merge, head } => write!(
                formatter,
                "merge {merge} is not the target head ({head}); reverting it would discard the \
                 commits merged after it"
            ),
            Self::NotAMergeCommit(commit) => {
                write!(formatter, "{commit} is not a two-parent merge commit")
            }
            Self::TreeMismatch { expected, actual } => write!(
                formatter,
                "revert produced tree {actual}, expected the pre-merge tree {expected}"
            ),
            Self::Workspace(detail) => write!(formatter, "workspace: {detail}"),
        }
    }
}

impl std::error::Error for RevertError {}

impl From<gitwork::GitError> for RevertError {
    fn from(error: gitwork::GitError) -> Self {
        Self::Git(error.0)
    }
}

/// What a completed revert did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertOutcome {
    /// The merge commit that was undone.
    pub reverted_merge: String,
    /// The revert commit now at the target head.
    pub revert_commit: String,
    /// The tree the target branch now has — identical to its pre-merge
    /// tree.
    pub restored_tree: String,
    /// The branch that was reverted.
    pub branch: String,
}

/// Reverts a merge the engine performed in a local repository.
///
/// Refuses unless `merge` is a two-parent merge commit *and* the current
/// head of `branch`: an engine that can only undo its own most recent act
/// is far safer than one that rewrites arbitrary history. The revert is
/// pushed as an ordinary fast-forward — nothing is force-pushed and
/// nothing is rewritten, so the record of both the merge and its undoing
/// survives.
///
/// # Errors
/// Returns [`RevertError`] when git fails, the merge is not the head, the
/// commit is not a merge, or the resulting tree is not the pre-merge tree.
pub fn revert_local_merge(
    repository: &Path,
    branch: &str,
    merge: &str,
    timestamp: &str,
    message: &str,
) -> Result<RevertOutcome, RevertError> {
    let remote_url = repository.to_string_lossy().into_owned();
    let work = tempfile::tempdir().map_err(|error| RevertError::Workspace(error.to_string()))?;
    gitwork::init_repo(work.path())?;
    gitwork::fetch(
        work.path(),
        &remote_url,
        &format!("refs/heads/{branch}"),
        None,
    )?;
    let head = gitwork::rev_parse(work.path(), "FETCH_HEAD")?;
    if head != merge {
        return Err(RevertError::NotHead {
            merge: merge.to_owned(),
            head,
        });
    }
    // A two-parent commit, or this is not a merge we created.
    let mainline = gitwork::rev_parse(work.path(), &format!("{merge}^1"))?;
    if gitwork::rev_parse(work.path(), &format!("{merge}^2")).is_err() {
        return Err(RevertError::NotAMergeCommit(merge.to_owned()));
    }
    let expected_tree = gitwork::tree_of(work.path(), &mainline)?;
    let revert = gitwork::revert_merge_commit(
        work.path(),
        merge,
        REVERT_BOT_NAME,
        REVERT_BOT_EMAIL,
        message,
        timestamp,
    )?;
    let actual_tree = gitwork::tree_of(work.path(), &revert)?;
    if actual_tree != expected_tree {
        return Err(RevertError::TreeMismatch {
            expected: expected_tree,
            actual: actual_tree,
        });
    }
    gitwork::push_commit(work.path(), &remote_url, &revert, branch, None)?;
    Ok(RevertOutcome {
        reverted_merge: merge.to_owned(),
        revert_commit: revert,
        restored_tree: expected_tree,
        branch: branch.to_owned(),
    })
}

/// Proves the revert path works, right now, on this machine.
///
/// Builds a throwaway repository, merges a synthetic publication branch
/// into it with the same primitive a real merge uses, reverts it with the
/// same primitive a real revert uses, and checks the tree came back. No
/// network, no database, no fixtures — a few hundred milliseconds of git
/// plumbing that turns "we have revert automation" from an assertion into
/// an observation.
#[must_use]
pub fn self_check() -> RevertReadiness {
    match run_self_check() {
        Ok(()) => RevertReadiness {
            capability: CAPABILITY.to_owned(),
            ready: true,
            detail: "self-check merged and reverted a synthetic tree".to_owned(),
        },
        Err(error) => RevertReadiness::unavailable(format!("self-check failed: {error}")),
    }
}

fn run_self_check() -> Result<(), RevertError> {
    const TIMESTAMP: &str = "1700000000 +0000";
    let work = tempfile::tempdir().map_err(|error| RevertError::Workspace(error.to_string()))?;
    let dir = work.path();
    gitwork::init_repo(dir)?;
    std::fs::write(dir.join("base.txt"), b"base\n")
        .map_err(|error| RevertError::Workspace(error.to_string()))?;
    let identity = [REVERT_BOT_NAME, REVERT_BOT_EMAIL];
    let base = empty_parent_commit(dir, &identity, TIMESTAMP)?;
    let overlay = gitwork::commit_overlay(
        dir,
        &base,
        &["base.txt".to_owned()],
        REVERT_BOT_NAME,
        REVERT_BOT_EMAIL,
        "self-check publication",
        TIMESTAMP,
    )?;
    let base_tree = gitwork::tree_of(dir, &base)?;
    let merge = gitwork::merge_commit(
        dir,
        &base,
        &overlay,
        REVERT_BOT_NAME,
        REVERT_BOT_EMAIL,
        "self-check merge",
        TIMESTAMP,
    )?;
    if gitwork::tree_of(dir, &merge)? != gitwork::tree_of(dir, &overlay)? {
        return Err(RevertError::TreeMismatch {
            expected: gitwork::tree_of(dir, &overlay)?,
            actual: gitwork::tree_of(dir, &merge)?,
        });
    }
    let revert = gitwork::revert_merge_commit(
        dir,
        &merge,
        REVERT_BOT_NAME,
        REVERT_BOT_EMAIL,
        "self-check revert",
        TIMESTAMP,
    )?;
    let reverted_tree = gitwork::tree_of(dir, &revert)?;
    if reverted_tree != base_tree {
        return Err(RevertError::TreeMismatch {
            expected: base_tree,
            actual: reverted_tree,
        });
    }
    Ok(())
}

/// A root commit with an empty tree, used only by the self-check.
fn empty_parent_commit(
    dir: &Path,
    identity: &[&str; 2],
    timestamp: &str,
) -> Result<String, RevertError> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["hash-object", "-t", "tree", "/dev/null"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .output()
        .map_err(|error| RevertError::Git(error.to_string()))?;
    if !output.status.success() {
        return Err(RevertError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    let empty_tree = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let commit = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["commit-tree", &empty_tree, "-m", "self-check root"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("GIT_AUTHOR_NAME", identity[0])
        .env("GIT_AUTHOR_EMAIL", identity[1])
        .env("GIT_AUTHOR_DATE", timestamp)
        .env("GIT_COMMITTER_NAME", identity[0])
        .env("GIT_COMMITTER_EMAIL", identity[1])
        .env("GIT_COMMITTER_DATE", timestamp)
        .output()
        .map_err(|error| RevertError::Git(error.to_string()))?;
    if !commit.status.success() {
        return Err(RevertError::Git(
            String::from_utf8_lossy(&commit.stderr).trim().to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&commit.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_self_check_passes_on_this_machine() {
        let readiness = self_check();
        assert!(readiness.ready, "{}", readiness.detail);
        assert_eq!(readiness.capability, CAPABILITY);
    }

    #[test]
    fn the_self_check_is_deterministic() {
        assert_eq!(self_check(), self_check());
    }

    #[test]
    fn an_unavailable_capability_is_not_ready() {
        let readiness = RevertReadiness::unavailable("no git");
        assert!(!readiness.ready);
        assert_eq!(readiness.detail, "no git");
    }
}
