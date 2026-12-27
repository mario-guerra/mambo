//! Local git plumbing for publication (SALSA-2-13 N8.6): assemble the
//! result-tree commit in a throwaway repository, fetch the pinned base,
//! push the publication branch, and enumerate a fetched remote tree for
//! canonical-digest comparison.
//!
//! Credential delivery is exactly the ticket-verified channel: the token
//! travels in a process-private environment variable consumed by a
//! per-invocation `credential.helper` — never in URLs, argv, or any file.

use std::path::Path;
use std::process::Command;

use crate::api::SecretToken;
use crate::archive::{FileMode, TreeFile};

/// The process-private environment variable the per-invocation credential
/// helper reads. Set only on child `git` processes that talk to the
/// authenticated remote.
pub const TOKEN_ENV: &str = "MAMBO_GITHUB_INSTALLATION_TOKEN";

/// The per-invocation credential helper: username is the fixed
/// `x-access-token`, password comes from the child's own environment —
/// the token never appears in argv-visible form or any file.
const CREDENTIAL_HELPER_CONFIG: &str = concat!(
    "credential.helper=!f() { echo username=x-access-token; ",
    "echo \"password=$MAMBO_GITHUB_INSTALLATION_TOKEN\"; }; f"
);

/// A failed git invocation (argv + stderr, token-redacted).
#[derive(Debug)]
pub struct GitError(pub String);

impl std::fmt::Display for GitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "git failed: {}", self.0)
    }
}

impl std::error::Error for GitError {}

/// Runs one git command in `dir`. `token` both feeds the credential
/// helper (via [`TOKEN_ENV`]) and is scrubbed from any error text.
fn run_git_raw(
    dir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    token: Option<&SecretToken>,
) -> Result<Vec<u8>, GitError> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    // A hermetic environment: no inherited credential or identity config.
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir);
    for (key, value) in envs {
        command.env(key, value);
    }
    if let Some(token) = token {
        command.env(TOKEN_ENV, token.reveal());
    }
    let output = command
        .output()
        .map_err(|error| GitError(format!("spawning git {args:?}: {error}")))?;
    if !output.status.success() {
        let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if let Some(token) = token
            && !token.reveal().is_empty()
        {
            stderr = stderr.replace(token.reveal(), "[REDACTED-TOKEN]");
        }
        return Err(GitError(format!(
            "git {} exited with {}: {}",
            args.join(" "),
            output.status,
            stderr.trim()
        )));
    }
    Ok(output.stdout)
}

fn run_git(
    dir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    token: Option<&SecretToken>,
) -> Result<String, GitError> {
    let stdout = run_git_raw(dir, args, envs, token)?;
    String::from_utf8(stdout)
        .map_err(|_| GitError(format!("git {args:?} produced non-UTF-8 output")))
}

/// The credential-helper arguments for authenticated remote operations.
/// The leading empty helper clears any inherited helpers.
fn credential_args() -> [&'static str; 4] {
    ["-c", "credential.helper=", "-c", CREDENTIAL_HELPER_CONFIG]
}

/// Initializes an empty throwaway repository in `dir`.
pub fn init_repo(dir: &Path) -> Result<(), GitError> {
    run_git(
        dir,
        &["init", "-q", "--initial-branch=mambo-work", "."],
        &[],
        None,
    )
    .map(|_| ())
}

/// Fetches one refspec (branch ref or pinned 40-hex commit) from the
/// remote through the credential helper.
pub fn fetch(
    dir: &Path,
    remote_url: &str,
    refspec: &str,
    token: Option<&SecretToken>,
) -> Result<(), GitError> {
    let credential = credential_args();
    let mut args: Vec<&str> = credential.to_vec();
    args.extend(["fetch", "-q", remote_url, refspec]);
    run_git(dir, &args, &[], token).map(|_| ())
}

/// The remote head of `refs/heads/<branch>`, if the branch exists.
pub fn ls_remote_head(
    dir: &Path,
    remote_url: &str,
    branch: &str,
    token: Option<&SecretToken>,
) -> Result<Option<String>, GitError> {
    let reference = format!("refs/heads/{branch}");
    let credential = credential_args();
    let mut args: Vec<&str> = credential.to_vec();
    args.extend(["ls-remote", remote_url, reference.as_str()]);
    let stdout = run_git(dir, &args, &[], token)?;
    Ok(stdout
        .lines()
        .find_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .filter(|sha| sha.len() == 40))
}

/// The remote's default-branch head (`HEAD`), if the repository holds any
/// commit (MAMBO-3-48). A local publication target without a single commit
/// has no base for a publication branch, and the caller refuses closed.
pub fn ls_remote_default_head(
    dir: &Path,
    remote_url: &str,
    token: Option<&SecretToken>,
) -> Result<Option<String>, GitError> {
    let credential = credential_args();
    let mut args: Vec<&str> = credential.to_vec();
    args.extend(["ls-remote", remote_url, "HEAD"]);
    let stdout = run_git(dir, &args, &[], token)?;
    Ok(stdout
        .lines()
        .find_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .filter(|sha| sha.len() == 40))
}

/// Pushes `commit` to `refs/heads/<branch>` (never force) through the
/// credential helper.
pub fn push_commit(
    dir: &Path,
    remote_url: &str,
    commit: &str,
    branch: &str,
    token: Option<&SecretToken>,
) -> Result<(), GitError> {
    let refspec = format!("{commit}:refs/heads/{branch}");
    let credential = credential_args();
    let mut args: Vec<&str> = credential.to_vec();
    args.extend(["push", "-q", remote_url, refspec.as_str()]);
    run_git(dir, &args, &[], token).map(|_| ())
}

/// Stages everything in the work tree and creates a commit whose tree is
/// exactly that content, authored and committed by the config-pinned bot
/// identity (N9.3). Returns the commit sha.
pub fn commit_worktree(
    dir: &Path,
    parent: &str,
    files: &[TreeFile],
    preserved_gitlinks: &[GitLink],
    bot_name: &str,
    bot_email: &str,
    message: &str,
) -> Result<String, GitError> {
    run_git(dir, &["add", "-A"], &[], None)?;
    // `git add -A` deliberately honors .gitignore, so explicitly force-add
    // only files enumerated by the validated tree. This retains
    // tracked-but-ignored paths without promoting ignored worktree residue.
    for file in files {
        run_git(dir, &["add", "-f", "--", &file.path], &[], None)?;
    }
    // Submodule gitlinks cannot travel through a `git archive` result
    // tree, so a validated tree never carries them; re-pin the base's
    // gitlinks verbatim so a publication never silently deletes an
    // operator-owned submodule pointer.
    for link in preserved_gitlinks {
        run_git(
            dir,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{},{}", link.oid, link.path),
            ],
            &[],
            None,
        )?;
    }
    let tree = run_git(dir, &["write-tree"], &[], None)?.trim().to_owned();
    let identity = [
        ("GIT_AUTHOR_NAME", bot_name),
        ("GIT_AUTHOR_EMAIL", bot_email),
        ("GIT_COMMITTER_NAME", bot_name),
        ("GIT_COMMITTER_EMAIL", bot_email),
    ];
    let commit = run_git(
        dir,
        &["commit-tree", &tree, "-p", parent, "-m", message],
        &identity,
        None,
    )?
    .trim()
    .to_owned();
    if commit.len() != 40 {
        return Err(GitError(format!("commit-tree produced {commit:?}")));
    }
    Ok(commit)
}

/// Commits `paths` *on top of* `base`'s tree instead of replacing it
/// (MAMBO-3-48): the base tree is read into the index, the enumerated
/// paths are staged from the work tree, and the resulting tree is
/// committed with the given factory identity and timestamp. Pinning both
/// git dates makes the commit a pure function of its inputs, so a crashed
/// publication re-derived from the same durable state converges on the
/// identical commit instead of a divergent twin. Returns the commit sha.
pub fn commit_overlay(
    dir: &Path,
    base: &str,
    paths: &[String],
    bot_name: &str,
    bot_email: &str,
    message: &str,
    timestamp: &str,
) -> Result<String, GitError> {
    run_git(dir, &["read-tree", base], &[], None)?;
    for path in paths {
        run_git(dir, &["add", "-f", "--", path], &[], None)?;
    }
    let tree = run_git(dir, &["write-tree"], &[], None)?.trim().to_owned();
    let identity = [
        ("GIT_AUTHOR_NAME", bot_name),
        ("GIT_AUTHOR_EMAIL", bot_email),
        ("GIT_AUTHOR_DATE", timestamp),
        ("GIT_COMMITTER_NAME", bot_name),
        ("GIT_COMMITTER_EMAIL", bot_email),
        ("GIT_COMMITTER_DATE", timestamp),
    ];
    let commit = run_git(
        dir,
        &["commit-tree", &tree, "-p", base, "-m", message],
        &identity,
        None,
    )?
    .trim()
    .to_owned();
    if commit.len() != 40 {
        return Err(GitError(format!("commit-tree produced {commit:?}")));
    }
    Ok(commit)
}

/// The author/committer identity recorded on a commit, for pinned-identity
/// verification: `(author name, author email, committer name, committer email)`.
pub fn commit_identity(
    dir: &Path,
    commit: &str,
) -> Result<(String, String, String, String), GitError> {
    let format = "--format=%an%n%ae%n%cn%n%ce";
    let stdout = run_git(dir, &["show", "-s", format, commit], &[], None)?;
    let mut lines = stdout.lines().map(str::to_owned);
    Ok((
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
    ))
}

/// Enumerates the complete tree of a fetched commit as validated
/// [`TreeFile`]s. Non-blob entries and non-canonical modes refuse the
/// enumeration: such a tree can never equal a validated archive.
pub fn remote_tree_files(dir: &Path, commit: &str) -> Result<Vec<TreeFile>, GitError> {
    enumerate_tree_files(dir, commit, false)
}

/// Enumerates a fetched commit's tree as [`TreeFile`]s, SKIPPING submodule
/// gitlink (`commit`) entries. For guard evaluation and prefix-filtered
/// content verification over a base the operator owns: `git archive` (the
/// canonical result-tree export) structurally omits gitlinks, so a
/// submodule pointer can never appear on the result side and carries no
/// blob content for any guard to compare. Never use this for
/// adoption-equality against a validated archive — that comparison stays
/// on the strict [`remote_tree_files`].
pub fn remote_tree_files_skipping_gitlinks(
    dir: &Path,
    commit: &str,
) -> Result<Vec<TreeFile>, GitError> {
    enumerate_tree_files(dir, commit, true)
}

/// A submodule pointer in a git tree: path plus the pinned commit oid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitLink {
    pub path: String,
    pub oid: String,
}

/// Enumerates the submodule gitlink entries of a fetched commit's tree,
/// for re-pinning them verbatim into a publication commit.
pub fn remote_tree_gitlinks(dir: &Path, commit: &str) -> Result<Vec<GitLink>, GitError> {
    let listing = run_git(dir, &["ls-tree", "-r", "-z", commit], &[], None)?;
    let mut links = Vec::new();
    for entry in listing.split('\0').filter(|entry| !entry.is_empty()) {
        let (meta, path) = entry
            .split_once('\t')
            .ok_or_else(|| GitError(format!("malformed ls-tree entry {entry:?}")))?;
        let mut fields = meta.split(' ');
        let _mode = fields.next().unwrap_or_default();
        let kind = fields.next().unwrap_or_default();
        let oid = fields.next().unwrap_or_default();
        if kind == "commit" {
            links.push(GitLink {
                path: path.to_owned(),
                oid: oid.to_owned(),
            });
        }
    }
    Ok(links)
}

fn enumerate_tree_files(
    dir: &Path,
    commit: &str,
    skip_gitlinks: bool,
) -> Result<Vec<TreeFile>, GitError> {
    let listing = run_git(dir, &["ls-tree", "-r", "-z", commit], &[], None)?;
    let mut files = Vec::new();
    for entry in listing.split('\0').filter(|entry| !entry.is_empty()) {
        // "<mode> <type> <oid>\t<path>"
        let (meta, path) = entry
            .split_once('\t')
            .ok_or_else(|| GitError(format!("malformed ls-tree entry {entry:?}")))?;
        let mut fields = meta.split(' ');
        let mode_text = fields.next().unwrap_or_default();
        let kind = fields.next().unwrap_or_default();
        let oid = fields.next().unwrap_or_default();
        if skip_gitlinks && kind == "commit" {
            continue;
        }
        if kind != "blob" {
            return Err(GitError(format!(
                "remote tree contains non-blob entry {path:?} ({kind})"
            )));
        }
        let mode = FileMode::from_git_mode(mode_text).ok_or_else(|| {
            GitError(format!(
                "remote tree entry {path:?} has non-canonical mode {mode_text}"
            ))
        })?;
        let content = run_git_raw(dir, &["cat-file", "blob", oid], &[], None)?;
        files.push(TreeFile {
            path: path.to_owned(),
            mode,
            content,
        });
    }
    Ok(files)
}

/// Creates a true two-parent merge commit of `head` into `base` whose
/// tree is exactly `head`'s tree (SALSA-3-26).
///
/// This is plumbing, not `git merge`: there is no merge driver, no index
/// resolution, and therefore no conflict and no possibility of a merge
/// producing content neither parent contained. It is the honest operation
/// for the factory's own publication branches, which are built as an
/// overlay on the pinned base — so the published tree *is* the merged
/// tree. Callers must have already established that `base` is the current
/// target head; a merge against a stale base is a caller-level refusal,
/// not something to paper over here.
///
/// Both git dates are pinned so the commit is a pure function of its
/// inputs, exactly as [`commit_overlay`] does. Keeping the merge commit a
/// real two-parent commit is what makes [`revert_merge_commit`] a
/// mechanical, conflict-free undo.
pub fn merge_commit(
    dir: &Path,
    base: &str,
    head: &str,
    bot_name: &str,
    bot_email: &str,
    message: &str,
    timestamp: &str,
) -> Result<String, GitError> {
    run_git(dir, &["read-tree", head], &[], None)?;
    let tree = run_git(dir, &["write-tree"], &[], None)?.trim().to_owned();
    let identity = [
        ("GIT_AUTHOR_NAME", bot_name),
        ("GIT_AUTHOR_EMAIL", bot_email),
        ("GIT_AUTHOR_DATE", timestamp),
        ("GIT_COMMITTER_NAME", bot_name),
        ("GIT_COMMITTER_EMAIL", bot_email),
        ("GIT_COMMITTER_DATE", timestamp),
    ];
    let commit = run_git(
        dir,
        &["commit-tree", &tree, "-p", base, "-p", head, "-m", message],
        &identity,
        None,
    )?
    .trim()
    .to_owned();
    if commit.len() != 40 {
        return Err(GitError(format!("commit-tree produced {commit:?}")));
    }
    Ok(commit)
}

/// Builds a two-parent 3-way merge commit whose tree is computed by
/// `git merge-tree --write-tree base head` (pure object-store 3-way merge,
/// failing closed on any conflict). Parent 1 is `base` (current target head)
/// and parent 2 is `head` (publication head), so `revert_merge_commit`
/// (`-m 1`) restores `base` identically.
pub fn three_way_merge_commit(
    dir: &Path,
    base: &str,
    head: &str,
    bot_name: &str,
    bot_email: &str,
    message: &str,
    timestamp: &str,
) -> Result<String, GitError> {
    let out = run_git(dir, &["merge-tree", "--write-tree", base, head], &[], None)?;
    let tree = out.lines().next().unwrap_or_default().trim().to_owned();
    if tree.len() != 40 || !tree.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(GitError(format!(
            "merge-tree produced invalid tree {tree:?}"
        )));
    }
    let identity = [
        ("GIT_AUTHOR_NAME", bot_name),
        ("GIT_AUTHOR_EMAIL", bot_email),
        ("GIT_AUTHOR_DATE", timestamp),
        ("GIT_COMMITTER_NAME", bot_name),
        ("GIT_COMMITTER_EMAIL", bot_email),
        ("GIT_COMMITTER_DATE", timestamp),
    ];
    let commit = run_git(
        dir,
        &["commit-tree", &tree, "-p", base, "-p", head, "-m", message],
        &identity,
        None,
    )?
    .trim()
    .to_owned();
    if commit.len() != 40 {
        return Err(GitError(format!("commit-tree produced {commit:?}")));
    }
    Ok(commit)
}

/// Reverts a merge commit created by [`merge_commit`] (SALSA-3-26).
///
/// The revert commit's tree is the merge's *first parent's* tree — the
/// mainline the merge was taken onto — and its single parent is the merge
/// commit itself, which is what `git revert -m 1` means. Because the tree
/// is taken wholesale rather than diffed, this can never conflict and
/// never half-apply: the target returns to exactly the content it had
/// before the merge.
///
/// Callers must have established that `merge` is the current target head,
/// so that nothing merged after it is silently discarded.
pub fn revert_merge_commit(
    dir: &Path,
    merge: &str,
    bot_name: &str,
    bot_email: &str,
    message: &str,
    timestamp: &str,
) -> Result<String, GitError> {
    let mainline = format!("{merge}^1");
    run_git(dir, &["read-tree", &mainline], &[], None)?;
    let tree = run_git(dir, &["write-tree"], &[], None)?.trim().to_owned();
    let identity = [
        ("GIT_AUTHOR_NAME", bot_name),
        ("GIT_AUTHOR_EMAIL", bot_email),
        ("GIT_AUTHOR_DATE", timestamp),
        ("GIT_COMMITTER_NAME", bot_name),
        ("GIT_COMMITTER_EMAIL", bot_email),
        ("GIT_COMMITTER_DATE", timestamp),
    ];
    let commit = run_git(
        dir,
        &["commit-tree", &tree, "-p", merge, "-m", message],
        &identity,
        None,
    )?
    .trim()
    .to_owned();
    if commit.len() != 40 {
        return Err(GitError(format!("commit-tree produced {commit:?}")));
    }
    Ok(commit)
}

/// The tree sha of a commit, for proving a merge or revert produced
/// exactly the content it claimed.
pub fn tree_of(dir: &Path, commit: &str) -> Result<String, GitError> {
    Ok(run_git(
        dir,
        &["rev-parse", &format!("{commit}^{{tree}}")],
        &[],
        None,
    )?
    .trim()
    .to_owned())
}

/// The repo-relative paths whose content or mode differs between two
/// commits, sorted (SALSA-3-26).
///
/// This is what a merge will *actually* change, as opposed to what the
/// request declared it would change — the input the merge-policy engine
/// recomputes a risk tier from.
pub fn changed_paths(dir: &Path, base: &str, head: &str) -> Result<Vec<String>, GitError> {
    let listing = run_git(
        dir,
        &["diff", "--name-only", "-z", "--no-renames", base, head],
        &[],
        None,
    )?;
    let mut paths: Vec<String> = listing
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// `git rev-parse <rev>` in `dir`.
pub fn rev_parse(dir: &Path, rev: &str) -> Result<String, GitError> {
    Ok(run_git(dir, &["rev-parse", rev], &[], None)?
        .trim()
        .to_owned())
}

/// Whether `ancestor` is an ancestor of (or equal to) `descendant`.
pub fn is_ancestor(dir: &Path, ancestor: &str, descendant: &str) -> Result<bool, GitError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .output()
        .map_err(|error| GitError(format!("spawning git merge-base: {error}")))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(GitError(format!(
            "git merge-base --is-ancestor {ancestor} {descendant} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}

/// One tree entry (`<mode> <kind> <oid>`) of `commit` at `path`, or
/// `None` when the path is absent from the commit's tree.
pub fn tree_entry(
    dir: &Path,
    commit: &str,
    path: &str,
) -> Result<Option<(String, String, String)>, GitError> {
    let listing = run_git(dir, &["ls-tree", "-z", commit, "--", path], &[], None)?;
    for entry in listing.split('\0').filter(|entry| !entry.is_empty()) {
        let (meta, entry_path) = entry
            .split_once('\t')
            .ok_or_else(|| GitError(format!("malformed ls-tree entry {entry:?}")))?;
        if entry_path != path {
            continue;
        }
        let mut fields = meta.split(' ');
        let mode = fields.next().unwrap_or_default().to_owned();
        let kind = fields.next().unwrap_or_default().to_owned();
        let oid = fields.next().unwrap_or_default().to_owned();
        return Ok(Some((mode, kind, oid)));
    }
    Ok(None)
}

/// The earliest merge commit on the ancestry path from `ancestor` to
/// `descendant` — the commit that brought `ancestor` into `descendant`'s
/// first-parent history — or `None` when the connection was fast-forward.
pub fn first_connecting_merge(
    dir: &Path,
    ancestor: &str,
    descendant: &str,
) -> Result<Option<String>, GitError> {
    let listing = run_git(
        dir,
        &[
            "rev-list",
            "--ancestry-path",
            "--merges",
            &format!("{ancestor}..{descendant}"),
        ],
        &[],
        None,
    )?;
    Ok(listing
        .split_whitespace()
        .last()
        .map(|commit| commit.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{ValidatedTree, canonical_tree_digest, materialize};

    /// A bare "remote" seeded with one base commit; returns
    /// (bare repo dir, base commit sha).
    fn bare_remote_with_base() -> (tempfile::TempDir, String) {
        let root = tempfile::tempdir().unwrap();
        let seed = root.path().join("seed");
        std::fs::create_dir(&seed).unwrap();
        init_repo(&seed).unwrap();
        std::fs::write(seed.join("README.md"), "# base\n").unwrap();
        let base = commit_in(&seed, "base commit");
        let bare = root.path().join("remote.git");
        run_git(
            root.path(),
            &["init", "-q", "--bare", bare.to_str().unwrap()],
            &[],
            None,
        )
        .unwrap();
        // Allow fetching pinned, unadvertised commits by sha, as GitHub
        // does. `--git-dir` keeps this working even where
        // `safe.bareRepository=explicit` is injected.
        run_git(
            root.path(),
            &[
                "--git-dir",
                bare.to_str().unwrap(),
                "config",
                "uploadpack.allowAnySHA1InWant",
                "true",
            ],
            &[],
            None,
        )
        .unwrap();
        push_commit(&seed, bare.to_str().unwrap(), &base, "main", None).unwrap();
        (root, base)
    }

    fn commit_in(dir: &Path, message: &str) -> String {
        run_git(dir, &["add", "-A"], &[], None).unwrap();
        let tree = run_git(dir, &["write-tree"], &[], None)
            .unwrap()
            .trim()
            .to_owned();
        let identity = [
            ("GIT_AUTHOR_NAME", "seed"),
            ("GIT_AUTHOR_EMAIL", "seed@example.invalid"),
            ("GIT_COMMITTER_NAME", "seed"),
            ("GIT_COMMITTER_EMAIL", "seed@example.invalid"),
        ];
        run_git(dir, &["commit-tree", &tree, "-m", message], &identity, None)
            .unwrap()
            .trim()
            .to_owned()
    }

    fn sample_tree() -> ValidatedTree {
        ValidatedTree {
            files: vec![
                TreeFile {
                    path: "src/lib.rs".to_owned(),
                    mode: FileMode::Regular,
                    content: b"pub fn publication() {}\n".to_vec(),
                },
                TreeFile {
                    path: "tools/run.sh".to_owned(),
                    mode: FileMode::Executable,
                    content: b"#!/bin/sh\nexit 0\n".to_vec(),
                },
            ],
        }
    }

    /// The full local round trip: materialize the validated tree, commit
    /// it on the pinned base with the bot identity, push the branch,
    /// re-fetch the remote head, enumerate its tree, and confirm the
    /// canonical tree digest matches content-for-content.
    #[test]
    fn assemble_push_fetch_and_reenumerate_round_trip() {
        let (root, base) = bare_remote_with_base();
        let remote = root.path().join("remote.git");
        let remote_url = remote.to_str().unwrap();

        let work = root.path().join("work");
        std::fs::create_dir(&work).unwrap();
        init_repo(&work).unwrap();
        fetch(&work, remote_url, &base, None).unwrap();
        let tree = sample_tree();
        materialize(&tree, &work).unwrap();
        let commit = commit_worktree(
            &work,
            &base,
            &tree.files,
            &[],
            "fab-mambo[bot]",
            "1+fab-mambo[bot]@users.noreply.github.com",
            "MAMBO publication test",
        )
        .unwrap();
        push_commit(&work, remote_url, &commit, "mambo/test-request", None).unwrap();

        // The pinned identity is on the commit, author and committer alike.
        let (author, author_email, committer, committer_email) =
            commit_identity(&work, &commit).unwrap();
        assert_eq!(author, "fab-mambo[bot]");
        assert_eq!(committer, "fab-mambo[bot]");
        assert_eq!(author_email, "1+fab-mambo[bot]@users.noreply.github.com");
        assert_eq!(committer_email, "1+fab-mambo[bot]@users.noreply.github.com");

        // Remote head agrees and the re-enumerated tree digest matches.
        let head = ls_remote_head(&work, remote_url, "mambo/test-request", None)
            .unwrap()
            .expect("branch exists");
        assert_eq!(head, commit);

        let verify = root.path().join("verify");
        std::fs::create_dir(&verify).unwrap();
        init_repo(&verify).unwrap();
        fetch(&verify, remote_url, "refs/heads/mambo/test-request", None).unwrap();
        let fetched = remote_tree_files(&verify, &head).unwrap();
        // The commit tree includes the base README (we committed on top of
        // the materialized files only — the work tree had exactly the
        // archive content, so the tree is exactly the archive content).
        assert_eq!(
            canonical_tree_digest(&fetched),
            canonical_tree_digest(&tree.files),
            "fetched remote tree must equal the validated archive content"
        );
        assert!(
            ls_remote_head(&verify, remote_url, "mambo/absent", None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn force_stages_validated_tracked_ignored_files_without_untracked_residue() {
        let (root, base) = bare_remote_with_base();
        let remote = root.path().join("remote.git");
        let work = root.path().join("ignored-work");
        std::fs::create_dir(&work).unwrap();
        init_repo(&work).unwrap();
        fetch(&work, remote.to_str().unwrap(), &base, None).unwrap();
        let tree = ValidatedTree {
            files: vec![
                TreeFile {
                    path: ".gitignore".to_owned(),
                    mode: FileMode::Regular,
                    content: b".fixture-secret\n".to_vec(),
                },
                TreeFile {
                    path: "infra/compose/.fixture-secret".to_owned(),
                    mode: FileMode::Regular,
                    content: b"synthetic-placeholder\n".to_vec(),
                },
                TreeFile {
                    path: "README.md".to_owned(),
                    mode: FileMode::Regular,
                    content: b"# base\n".to_vec(),
                },
            ],
        };
        materialize(&tree, &work).unwrap();
        std::fs::create_dir_all(work.join("untracked")).unwrap();
        std::fs::write(
            work.join("untracked/.fixture-secret"),
            "not in result tree\n",
        )
        .unwrap();
        let commit = commit_worktree(
            &work,
            &base,
            &tree.files,
            &[],
            "bot",
            "bot@example.invalid",
            "test",
        )
        .unwrap();
        let published = remote_tree_files(&work, &commit).unwrap();
        assert!(
            published
                .iter()
                .any(|file| file.path == "infra/compose/.fixture-secret"
                    && file.content == b"synthetic-placeholder\n")
        );
        assert!(
            !published
                .iter()
                .any(|file| file.path == "untracked/.fixture-secret")
        );
    }

    /// A non-canonical entry (symlink) in a remote tree refuses
    /// enumeration instead of silently comparing.
    #[cfg(unix)]
    #[test]
    fn remote_tree_with_symlink_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo).unwrap();
        std::fs::write(repo.join("real.txt"), "x").unwrap();
        std::os::unix::fs::symlink("real.txt", repo.join("link.txt")).unwrap();
        let commit = commit_in(&repo, "with symlink");
        let error = remote_tree_files(&repo, &commit).unwrap_err();
        assert!(error.0.contains("non-canonical mode"), "{error}");
    }

    /// A submodule gitlink refuses the strict enumeration but is skipped
    /// by the guard-side variant, which still returns every blob.
    #[test]
    fn gitlink_refused_strictly_but_skipped_for_guards() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo).unwrap();
        std::fs::write(repo.join("real.txt"), "x").unwrap();
        run_git(&repo, &["add", "."], &[], None).unwrap();
        // A gitlink entry without a live submodule: mode 160000 cacheinfo.
        // Committed via write-tree directly — `git add -A` would drop the
        // index entry for the absent worktree path.
        run_git(
            &repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,0000000000000000000000000000000000000001,site",
            ],
            &[],
            None,
        )
        .unwrap();
        let tree = run_git(&repo, &["write-tree"], &[], None).unwrap();
        let identity = [
            ("GIT_AUTHOR_NAME", "seed"),
            ("GIT_AUTHOR_EMAIL", "seed@example.invalid"),
            ("GIT_COMMITTER_NAME", "seed"),
            ("GIT_COMMITTER_EMAIL", "seed@example.invalid"),
        ];
        let commit = run_git(
            &repo,
            &["commit-tree", tree.trim(), "-m", "with gitlink"],
            &identity,
            None,
        )
        .unwrap()
        .trim()
        .to_owned();

        let error = remote_tree_files(&repo, &commit).unwrap_err();
        assert!(error.0.contains("non-blob entry"), "{error}");

        let files = remote_tree_files_skipping_gitlinks(&repo, &commit).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "real.txt");

        let links = remote_tree_gitlinks(&repo, &commit).unwrap();
        assert_eq!(
            links,
            vec![GitLink {
                path: "site".to_owned(),
                oid: "0000000000000000000000000000000000000001".to_owned(),
            }]
        );

        // A publication commit on this base re-pins the gitlink verbatim:
        // the submodule pointer survives even though no validated archive
        // can carry it.
        run_git(
            &repo,
            &["update-ref", "refs/heads/base", &commit],
            &[],
            None,
        )
        .unwrap();
        let work = root.path().join("work");
        std::fs::create_dir(&work).unwrap();
        init_repo(&work).unwrap();
        fetch(&work, repo.to_str().unwrap(), "refs/heads/base", None).unwrap();
        let tree = sample_tree();
        materialize(&tree, &work).unwrap();
        let published = commit_worktree(
            &work,
            &commit,
            &tree.files,
            &links,
            "bot",
            "bot@example.invalid",
            "publication with preserved gitlink",
        )
        .unwrap();
        assert_eq!(remote_tree_gitlinks(&work, &published).unwrap(), links);
        let published_files = remote_tree_files_skipping_gitlinks(&work, &published).unwrap();
        assert_eq!(
            canonical_tree_digest(&published_files),
            canonical_tree_digest(&tree.files),
            "blob content must still equal the validated archive"
        );
    }

    /// The operator-merge adoption facts: ancestry, per-path tree
    /// entries, and the merge commit that connected the publication to
    /// the target history.
    #[test]
    fn ancestry_tree_entry_and_connecting_merge_describe_an_operator_merge() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo).unwrap();
        let identity = [
            ("GIT_AUTHOR_NAME", "seed"),
            ("GIT_AUTHOR_EMAIL", "seed@example.invalid"),
            ("GIT_COMMITTER_NAME", "seed"),
            ("GIT_COMMITTER_EMAIL", "seed@example.invalid"),
        ];
        let commit_on = |parent: Option<&str>, message: &str| -> String {
            run_git(&repo, &["add", "-A"], &[], None).unwrap();
            let tree = run_git(&repo, &["write-tree"], &[], None)
                .unwrap()
                .trim()
                .to_owned();
            let mut args = vec!["commit-tree", tree.as_str()];
            if let Some(parent) = parent {
                args.extend(["-p", parent]);
            }
            args.extend(["-m", message]);
            run_git(&repo, &args, &identity, None)
                .unwrap()
                .trim()
                .to_owned()
        };
        std::fs::write(repo.join("base.txt"), "base\n").unwrap();
        let base = commit_on(None, "base");
        run_git(&repo, &["update-ref", "refs/heads/main", &base], &[], None).unwrap();

        // The publication: one file on top of the base.
        std::fs::write(repo.join("published.txt"), "published\n").unwrap();
        let publication = commit_on(Some(&base), "publication");

        // Main moves past the base, then the operator merges.
        run_git(&repo, &["checkout", "-q", "main"], &[], None).unwrap();
        std::fs::write(repo.join("drift.txt"), "drift\n").unwrap();
        let drift = commit_on(Some(&base), "drift");
        run_git(&repo, &["update-ref", "refs/heads/main", &drift], &[], None).unwrap();
        run_git(&repo, &["checkout", "-q", "main"], &[], None).unwrap();
        run_git(
            &repo,
            &["merge", "--no-ff", "-m", "operator merge", &publication],
            &identity,
            None,
        )
        .unwrap();
        let merged = rev_parse(&repo, "main").unwrap();

        assert!(is_ancestor(&repo, &publication, &merged).unwrap());
        assert!(!is_ancestor(&repo, &merged, &publication).unwrap());
        assert_eq!(
            first_connecting_merge(&repo, &publication, &merged).unwrap(),
            Some(merged.clone())
        );
        assert_eq!(first_connecting_merge(&repo, &drift, &drift).unwrap(), None);

        let (mode, kind, _) = tree_entry(&repo, &merged, "published.txt")
            .unwrap()
            .expect("published file is in the merged tree");
        assert_eq!((mode.as_str(), kind.as_str()), ("100644", "blob"));
        assert_eq!(
            tree_entry(&repo, &merged, "published.txt").unwrap(),
            tree_entry(&repo, &publication, "published.txt").unwrap()
        );
        assert_eq!(tree_entry(&repo, &base, "published.txt").unwrap(), None);
    }

    #[test]
    fn git_errors_redact_the_token() {
        let root = tempfile::tempdir().unwrap();
        let token = SecretToken::new("ghs_redactme123".to_owned());
        // Fetching a nonexistent remote fails; the error must not carry
        // the token even though the child env did.
        let work = root.path().join("w");
        std::fs::create_dir(&work).unwrap();
        init_repo(&work).unwrap();
        let error = fetch(
            &work,
            root.path().join("missing.git").to_str().unwrap(),
            "refs/heads/main",
            Some(&token),
        )
        .unwrap_err();
        assert!(!error.0.contains("ghs_redactme123"));
    }

    #[test]
    fn three_way_merge_commit_merges_disjoint_branches_and_fails_closed_on_conflict() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo).unwrap();
        let git = |args: &[&str]| {
            run_git(
                &repo,
                args,
                &[
                    ("GIT_AUTHOR_NAME", "t"),
                    ("GIT_AUTHOR_EMAIL", "t@t"),
                    ("GIT_COMMITTER_NAME", "t"),
                    ("GIT_COMMITTER_EMAIL", "t@t"),
                ],
                None,
            )
            .unwrap()
        };
        std::fs::write(repo.join("shared.txt"), "base\n").unwrap();
        git(&["add", "shared.txt"]);
        git(&["commit", "-m", "base"]);
        let base = rev_parse(&repo, "HEAD").unwrap();

        // Branch 1 (drifted main): adds drift.txt.
        std::fs::write(repo.join("drift.txt"), "drifted\n").unwrap();
        git(&["add", "drift.txt"]);
        git(&["commit", "-m", "drift"]);
        let drift = rev_parse(&repo, "HEAD").unwrap();

        // Branch 2 (publication from base): adds published.txt.
        git(&["checkout", "-b", "pub", &base]);
        std::fs::write(repo.join("published.txt"), "published\n").unwrap();
        git(&["add", "published.txt"]);
        git(&["commit", "-m", "pub"]);
        let pub_head = rev_parse(&repo, "HEAD").unwrap();

        let merged = three_way_merge_commit(
            &repo,
            &drift,
            &pub_head,
            "mambo-bot",
            "bot@mambo",
            "disjoint merge",
            "1700000000 +0000",
        )
        .expect("disjoint branches merge cleanly");

        // Both sides are preserved verbatim in the merged tree.
        assert_eq!(
            tree_entry(&repo, &merged, "drift.txt").unwrap(),
            tree_entry(&repo, &drift, "drift.txt").unwrap()
        );
        assert_eq!(
            tree_entry(&repo, &merged, "published.txt").unwrap(),
            tree_entry(&repo, &pub_head, "published.txt").unwrap()
        );

        // Conflicting edit on shared.txt fails closed.
        git(&["checkout", "-b", "conflict-a", &base]);
        std::fs::write(repo.join("shared.txt"), "side a\n").unwrap();
        git(&["add", "shared.txt"]);
        git(&["commit", "-m", "a"]);
        let ca = rev_parse(&repo, "HEAD").unwrap();

        git(&["checkout", "-b", "conflict-b", &base]);
        std::fs::write(repo.join("shared.txt"), "side b\n").unwrap();
        git(&["add", "shared.txt"]);
        git(&["commit", "-m", "b"]);
        let cb = rev_parse(&repo, "HEAD").unwrap();

        assert!(
            three_way_merge_commit(
                &repo,
                &ca,
                &cb,
                "mambo-bot",
                "bot@mambo",
                "conflict",
                "1700000000 +0000",
            )
            .is_err(),
            "conflicting edits must fail closed"
        );
    }
}
