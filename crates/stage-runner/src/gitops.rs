//! Host-side git transport for execution stages (SALSA-2-10).
//!
//! Patches travel between stages as git bundles: `code`/`fix` export
//! `pinned_base..HEAD` as a bundle after quiescence; `review`/`fix`/`test`
//! materialize the incoming `patch.v1` bundle onto a clean checkout of the
//! pinned base BEFORE workload launch. Every bundle is validated fail-closed:
//! the header must carry exactly the pinned base as its sole prerequisite and
//! exactly one head ref, `git bundle verify` must pass, and after fetch +
//! detached checkout the workspace `HEAD` must equal the bundle head.

use std::fmt;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Typed failures for bundle transport. No variant carries repository
/// content beyond commit ids and git's own diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitOpsError {
    /// Filesystem-level failure while staging bundle bytes.
    Io(String),
    /// A git invocation failed; `detail` is the trailing stderr.
    Git { operation: String, detail: String },
    /// The bundle bytes do not form a well-formed v2 bundle header.
    InvalidBundle(String),
    /// The bundle's prerequisites are not exactly the pinned base.
    BaseMismatch {
        expected: String,
        prerequisites: Vec<String>,
    },
    /// Post-materialization `HEAD` does not equal the bundle head.
    HeadMismatch { expected: String, actual: String },
    /// The pinned base is not a full 40-hex commit id.
    InvalidBase(String),
}

impl fmt::Display for GitOpsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(detail) => write!(f, "git transport io failure: {detail}"),
            Self::Git { operation, detail } => write!(f, "git {operation} failed: {detail}"),
            Self::InvalidBundle(detail) => write!(f, "invalid git bundle: {detail}"),
            Self::BaseMismatch {
                expected,
                prerequisites,
            } => write!(
                f,
                "bundle prerequisites {prerequisites:?} do not match pinned base {expected}"
            ),
            Self::HeadMismatch { expected, actual } => {
                write!(
                    f,
                    "workspace HEAD {actual} does not match bundle head {expected}"
                )
            }
            Self::InvalidBase(base) => {
                write!(f, "pinned base is not a full commit id: {base}")
            }
        }
    }
}

impl std::error::Error for GitOpsError {}

/// Parsed v2 bundle header: prerequisite commit ids and `(commit, refname)`
/// pairs, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleHeader {
    pub prerequisites: Vec<String>,
    pub refs: Vec<(String, String)>,
}

impl BundleHeader {
    /// The single head commit the bundle advertises. Bundles with zero or
    /// multiple refs are rejected: stage patches carry exactly one head.
    pub fn head(&self) -> Result<&str, GitOpsError> {
        match self.refs.as_slice() {
            [(commit, _)] => Ok(commit),
            [] => Err(GitOpsError::InvalidBundle(
                "bundle carries no refs".to_owned(),
            )),
            _ => Err(GitOpsError::InvalidBundle(format!(
                "bundle carries {} refs; exactly one head is required",
                self.refs.len()
            ))),
        }
    }
}

fn is_full_commit_id(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Parse the textual header of a v2 git bundle without invoking git. The
/// header ends at the first empty line; pack data is never inspected.
pub fn parse_bundle_header(bytes: &[u8]) -> Result<BundleHeader, GitOpsError> {
    const SIGNATURE: &[u8] = b"# v2 git bundle\n";
    let rest = bytes
        .strip_prefix(SIGNATURE)
        .ok_or_else(|| GitOpsError::InvalidBundle("missing v2 bundle signature".to_owned()))?;

    let mut prerequisites = Vec::new();
    let mut refs = Vec::new();
    let mut remaining = rest;
    loop {
        let newline = remaining
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or_else(|| GitOpsError::InvalidBundle("unterminated bundle header".to_owned()))?;
        let line = &remaining[..newline];
        remaining = &remaining[newline + 1..];
        if line.is_empty() {
            break;
        }
        let line = std::str::from_utf8(line)
            .map_err(|_| GitOpsError::InvalidBundle("non-UTF-8 bundle header line".to_owned()))?;
        if let Some(prerequisite) = line.strip_prefix('-') {
            let commit = prerequisite.split(' ').next().unwrap_or_default();
            if !is_full_commit_id(commit) {
                return Err(GitOpsError::InvalidBundle(format!(
                    "malformed prerequisite line: {line}"
                )));
            }
            prerequisites.push(commit.to_owned());
        } else {
            let (commit, refname) = line
                .split_once(' ')
                .ok_or_else(|| GitOpsError::InvalidBundle(format!("malformed ref line: {line}")))?;
            if !is_full_commit_id(commit) || refname.is_empty() {
                return Err(GitOpsError::InvalidBundle(format!(
                    "malformed ref line: {line}"
                )));
            }
            refs.push((commit.to_owned(), refname.to_owned()));
        }
    }
    if refs.is_empty() {
        return Err(GitOpsError::InvalidBundle(
            "bundle carries no refs".to_owned(),
        ));
    }
    Ok(BundleHeader {
        prerequisites,
        refs,
    })
}

pub(crate) fn run_git(workspace: &Path, args: &[&str]) -> Result<Vec<u8>, GitOpsError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(args)
        .output()
        .map_err(|error| GitOpsError::Io(format!("cannot spawn git: {error}")))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        Err(GitOpsError::Git {
            operation: args.first().copied().unwrap_or("git").to_owned(),
            detail: tail,
        })
    }
}

/// `git rev-parse HEAD` of the workspace checkout.
pub fn rev_parse_head(workspace: &Path) -> Result<String, GitOpsError> {
    let stdout = run_git(workspace, &["rev-parse", "HEAD"])?;
    let head = String::from_utf8_lossy(&stdout).trim().to_owned();
    if is_full_commit_id(&head) {
        Ok(head)
    } else {
        Err(GitOpsError::Git {
            operation: "rev-parse".to_owned(),
            detail: format!("unexpected HEAD value: {head}"),
        })
    }
}

/// Detached checkout of an arbitrary commit, with one fetch-on-miss retry
/// against `origin` (MAMBO-6-04): a budget-stop checkpoint commit may have
/// landed in the source repository after this workspace was cloned. The
/// resulting `HEAD` must equal the requested commit.
pub fn checkout_detached(workspace: &Path, commit: &str) -> Result<(), GitOpsError> {
    if !is_full_commit_id(commit) {
        return Err(GitOpsError::Git {
            operation: "checkout".to_owned(),
            detail: format!("not a full commit id: {commit}"),
        });
    }
    let probe = format!("{commit}^{{commit}}");
    if run_git(workspace, &["cat-file", "-e", &probe]).is_err() {
        run_git(workspace, &["fetch", "--quiet", "origin"])?;
        run_git(workspace, &["cat-file", "-e", &probe])?;
    }
    run_git(workspace, &["checkout", "--quiet", "--detach", commit])?;
    let actual = rev_parse_head(workspace)?;
    if actual == commit {
        Ok(())
    } else {
        Err(GitOpsError::HeadMismatch {
            expected: commit.to_owned(),
            actual,
        })
    }
}

/// Materialize a `patch.v1` bundle onto a workspace checked out at
/// `pinned_base`. Header validation (sole prerequisite == pinned base,
/// exactly one head) happens BEFORE any git invocation; then the bundle is
/// verified, fetched, and checked out detached, and the resulting `HEAD`
/// must equal the bundle head. Returns the materialized head commit id.
pub fn materialize_patch(
    workspace: &Path,
    pinned_base: &str,
    bundle: &[u8],
) -> Result<String, GitOpsError> {
    if !is_full_commit_id(pinned_base) {
        return Err(GitOpsError::InvalidBase(pinned_base.to_owned()));
    }
    let header = parse_bundle_header(bundle)?;
    if header.prerequisites.as_slice() != [pinned_base.to_owned()] {
        return Err(GitOpsError::BaseMismatch {
            expected: pinned_base.to_owned(),
            prerequisites: header.prerequisites,
        });
    }
    let head = header.head()?.to_owned();

    let staging = tempfile::tempdir()
        .map_err(|error| GitOpsError::Io(format!("cannot stage bundle: {error}")))?;
    let bundle_path = staging.path().join("patch.bundle");
    fs::write(&bundle_path, bundle)
        .map_err(|error| GitOpsError::Io(format!("cannot write bundle: {error}")))?;
    let bundle_arg = bundle_path.to_string_lossy().into_owned();

    run_git(workspace, &["bundle", "verify", "--quiet", &bundle_arg])?;
    let refname = header.refs[0].1.clone();
    run_git(workspace, &["fetch", "--quiet", &bundle_arg, &refname])?;
    run_git(workspace, &["checkout", "--quiet", "--detach", &head])?;

    let actual = rev_parse_head(workspace)?;
    if actual == head {
        Ok(head)
    } else {
        Err(GitOpsError::HeadMismatch {
            expected: head,
            actual,
        })
    }
}

/// A validated `pinned_base..HEAD` export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedPatch {
    pub bundle: Vec<u8>,
    pub head: String,
}

/// Export `pinned_base..HEAD` as a git bundle and validate the produced
/// bytes (git-side `bundle verify` plus header sanity: sole prerequisite is
/// the pinned base and the single head is the workspace `HEAD`).
pub fn export_bundle(workspace: &Path, pinned_base: &str) -> Result<ExportedPatch, GitOpsError> {
    if !is_full_commit_id(pinned_base) {
        return Err(GitOpsError::InvalidBase(pinned_base.to_owned()));
    }
    let head = rev_parse_head(workspace)?;
    let staging = tempfile::tempdir()
        .map_err(|error| GitOpsError::Io(format!("cannot stage bundle: {error}")))?;
    let bundle_path = staging.path().join("patch.bundle");
    let bundle_arg = bundle_path.to_string_lossy().into_owned();
    let range = format!("{pinned_base}..HEAD");

    run_git(workspace, &["bundle", "create", &bundle_arg, &range])?;
    run_git(workspace, &["bundle", "verify", "--quiet", &bundle_arg])?;
    let bundle = fs::read(&bundle_path)
        .map_err(|error| GitOpsError::Io(format!("cannot read bundle: {error}")))?;

    let header = parse_bundle_header(&bundle)?;
    if header.prerequisites.as_slice() != [pinned_base.to_owned()] {
        return Err(GitOpsError::BaseMismatch {
            expected: pinned_base.to_owned(),
            prerequisites: header.prerequisites,
        });
    }
    let bundle_head = header.head()?;
    if bundle_head != head {
        return Err(GitOpsError::HeadMismatch {
            expected: head,
            actual: bundle_head.to_owned(),
        });
    }
    Ok(ExportedPatch { bundle, head })
}

/// Export the textual diff `pinned_base..HEAD` (`patch-diff.v1`).
pub fn export_diff(workspace: &Path, pinned_base: &str) -> Result<Vec<u8>, GitOpsError> {
    if !is_full_commit_id(pinned_base) {
        return Err(GitOpsError::InvalidBase(pinned_base.to_owned()));
    }
    run_git(workspace, &["diff", &format!("{pinned_base}..HEAD")])
}

/// One committed file's bytes at `commit` (`git show <commit>:<path>`),
/// for the verify stage's base-vs-candidate guard comparisons
/// (MAMBO-3-50). `Ok(None)` when the path does not exist at that commit.
pub fn show_file(
    workspace: &Path,
    commit: &str,
    path: &str,
) -> Result<Option<Vec<u8>>, GitOpsError> {
    if !is_full_commit_id(commit) {
        return Err(GitOpsError::Git {
            operation: "show".to_owned(),
            detail: format!("not a full commit id: {commit}"),
        });
    }
    let spec = format!("{commit}:{path}");
    if run_git(workspace, &["cat-file", "-e", &spec]).is_err() {
        return Ok(None);
    }
    run_git(workspace, &["show", &spec]).map(Some)
}

/// Canonical result-tree export (SALSA-2-11, defect 4): `git archive` of
/// one committed tree in uncompressed tar format. The bytes represent the
/// committed repository tree ONLY — `.git` and anything untracked
/// (including runner-owned directories) are structurally excluded by
/// `git archive`. The caller addresses the bytes by their CAS SHA-256;
/// a Git commit or tree id is never the result-tree digest.
///
/// `tar.umask` is pinned to 022: `git archive` derives tar entry modes as
/// `0666/0777 & ~tar.umask`, and its default umask of 002 emits 664/775 —
/// which publish admission (gh::archive) refuses as non-canonical. Pinning
/// restores the canonical 644/755 the tree entries represent.
pub fn export_archive(workspace: &Path, commit: &str) -> Result<Vec<u8>, GitOpsError> {
    if !is_full_commit_id(commit) {
        return Err(GitOpsError::Git {
            operation: "archive".to_owned(),
            detail: format!("not a full commit id: {commit}"),
        });
    }
    run_git(
        workspace,
        &["-c", "tar.umask=022", "archive", "--format=tar", commit],
    )
}

/// Worktree mutations relative to `HEAD`, as `git status --porcelain`
/// entries (tracked and untracked), EXCLUDING paths beneath the named
/// top-level directories (the runner-owned input/output directories). Any
/// returned entry means the tested filesystem cannot be represented by the
/// canonical committed-tree archive and the caller must fail closed.
pub fn worktree_mutations(
    workspace: &Path,
    excluded_top_level: &[&str],
) -> Result<Vec<String>, GitOpsError> {
    let stdout = run_git(
        workspace,
        &["status", "--porcelain", "--untracked-files=all"],
    )?;
    let text = String::from_utf8_lossy(&stdout);
    let under_excluded = |side: &str| {
        excluded_top_level
            .iter()
            .any(|excluded| side == *excluded || side.starts_with(&format!("{excluded}/")))
    };
    Ok(text
        .lines()
        .filter(|line| !line.is_empty())
        .filter(|line| {
            // Porcelain v1: two status columns, a space, then the path
            // (rename entries use `old -> new`; either side counts).
            let path = line.get(3..).unwrap_or("");
            path.is_empty() || !path.split(" -> ").all(under_excluded)
        })
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn git_in(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn commit_file(dir: &Path, name: &str, content: &str, message: &str) {
        fs::write(dir.join(name), content).unwrap();
        git_in(dir, &["add", "."]);
        git_in(
            dir,
            &[
                "-c",
                "user.name=mambo-test",
                "-c",
                "user.email=mambo-test@example.invalid",
                "commit",
                "--quiet",
                "-m",
                message,
            ],
        );
    }

    /// A base repo with one commit, returning (tempdir, base commit id).
    fn base_repo() -> (tempfile::TempDir, PathBuf, String) {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
        commit_file(&repo, "base.txt", "base\n", "base commit");
        let base = rev_parse_head(&repo).unwrap();
        (temp, repo, base)
    }

    fn clone_at(source: &Path, destination: &Path, commit: &str) {
        let source_arg = source.to_string_lossy().into_owned();
        let destination_arg = destination.to_string_lossy().into_owned();
        let output = Command::new("git")
            .args(["clone", "--quiet", &source_arg, &destination_arg])
            .output()
            .expect("spawn git clone");
        assert!(output.status.success());
        git_in(destination, &["checkout", "--quiet", "--detach", commit]);
    }

    #[test]
    fn export_then_materialize_round_trips_one_commit() {
        let (temp, repo, base) = base_repo();
        commit_file(&repo, "work.txt", "patch\n", "stage work");
        let exported = export_bundle(&repo, &base).unwrap();
        assert_ne!(exported.head, base);

        let target = temp.path().join("target");
        clone_at(&repo, &target, &base);
        git_in(&repo, &["checkout", "--quiet", "--detach", &base]); // base stays source-of-truth
        let head = materialize_patch(&target, &base, &exported.bundle).unwrap();
        assert_eq!(head, exported.head);
        assert_eq!(rev_parse_head(&target).unwrap(), exported.head);
        assert_eq!(
            fs::read_to_string(target.join("work.txt")).unwrap(),
            "patch\n"
        );
    }

    #[test]
    fn export_archive_emits_canonical_tar_modes() {
        let (_temp, repo, _base) = base_repo();
        let script = repo.join("run.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        let mut permissions = fs::metadata(&script).unwrap().permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o755);
        }
        fs::set_permissions(&script, permissions).unwrap();
        git_in(&repo, &["add", "."]);
        git_in(
            &repo,
            &[
                "-c",
                "user.name=mambo-test",
                "-c",
                "user.email=mambo-test@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "add executable",
            ],
        );
        let head = rev_parse_head(&repo).unwrap();

        let archive = export_archive(&repo, &head).unwrap();
        // Tar header: name at 0..100, mode octal text at 100..108. git
        // archive defaults to tar.umask=002 (modes 664/775); the export
        // must pin it so publish admission's 644/755 check accepts.
        let mut offset = 0;
        let mut modes = std::collections::BTreeMap::new();
        while offset + 512 <= archive.len() {
            let header = &archive[offset..offset + 512];
            if header.iter().all(|&byte| byte == 0) {
                break;
            }
            let name = String::from_utf8_lossy(&header[..100])
                .trim_end_matches('\0')
                .to_owned();
            let mode = u32::from_str_radix(
                String::from_utf8_lossy(&header[100..108])
                    .trim_end_matches('\0')
                    .trim(),
                8,
            )
            .unwrap_or(0)
                & 0o7777;
            let size = usize::from_str_radix(
                String::from_utf8_lossy(&header[124..136])
                    .trim_end_matches('\0')
                    .trim(),
                8,
            )
            .unwrap_or(0);
            if header[156] == b'0' || header[156] == 0 {
                modes.insert(name, mode);
            }
            offset += 512 + size.div_ceil(512) * 512;
        }
        assert_eq!(modes.get("base.txt"), Some(&0o644));
        assert_eq!(modes.get("run.sh"), Some(&0o755));
    }

    #[test]
    fn materialize_rejects_wrong_base_before_any_git_work() {
        let (temp, repo, base) = base_repo();
        commit_file(&repo, "work.txt", "patch\n", "stage work");
        let exported = export_bundle(&repo, &base).unwrap();
        let target = temp.path().join("missing-target"); // never created: proves no git ran
        let wrong_base = "0".repeat(40);
        let error = materialize_patch(&target, &wrong_base, &exported.bundle).unwrap_err();
        assert_eq!(
            error,
            GitOpsError::BaseMismatch {
                expected: wrong_base,
                prerequisites: vec![base],
            }
        );
    }

    #[test]
    fn materialize_rejects_doctored_head_before_checkout_lands() {
        let (temp, repo, base) = base_repo();
        commit_file(&repo, "work.txt", "patch\n", "stage work");
        let exported = export_bundle(&repo, &base).unwrap();

        // Doctor the advertised head commit in the header without touching
        // pack bytes: the fetch of the advertised object must fail loudly.
        // Substitute a final hex char guaranteed to differ from the real one
        // (a fixed "0" was a no-op whenever the SHA already ended in '0').
        let replacement = if exported.head.ends_with('0') {
            "1"
        } else {
            "0"
        };
        let doctored_head = format!("{}{}", &exported.head[..39], replacement);
        let text = String::from_utf8_lossy(&exported.bundle).into_owned();
        let doctored = text
            .replacen(&exported.head, &doctored_head, 1)
            .into_bytes();

        let target = temp.path().join("target");
        clone_at(&repo, &target, &base);
        let error = materialize_patch(&target, &base, &doctored).unwrap_err();
        assert!(
            !matches!(error, GitOpsError::Io(_)),
            "doctored head must be a validation failure, got {error:?}"
        );
        assert_eq!(rev_parse_head(&target).unwrap(), base, "HEAD must not move");
    }

    #[test]
    fn export_refuses_empty_range_and_diff_reflects_changes() {
        let (_temp, repo, base) = base_repo();
        let error = export_bundle(&repo, &base).unwrap_err();
        assert!(matches!(error, GitOpsError::Git { .. }));

        commit_file(&repo, "work.txt", "patch\n", "stage work");
        let diff = export_diff(&repo, &base).unwrap();
        let diff_text = String::from_utf8(diff).unwrap();
        assert!(diff_text.contains("+patch"));
    }

    #[test]
    fn bundle_header_parser_is_strict() {
        assert!(matches!(
            parse_bundle_header(b"# v3 git bundle\n\n"),
            Err(GitOpsError::InvalidBundle(_))
        ));
        assert!(matches!(
            parse_bundle_header(b"# v2 git bundle\n\n"),
            Err(GitOpsError::InvalidBundle(_))
        ));
        let one = format!(
            "# v2 git bundle\n-{} \n{} HEAD\n\n",
            "a".repeat(40),
            "b".repeat(40)
        );
        let header = parse_bundle_header(one.as_bytes()).unwrap();
        assert_eq!(header.prerequisites, vec!["a".repeat(40)]);
        assert_eq!(header.head().unwrap(), "b".repeat(40));

        let two_refs = format!(
            "# v2 git bundle\n{} HEAD\n{} refs/heads/main\n\n",
            "b".repeat(40),
            "c".repeat(40)
        );
        let header = parse_bundle_header(two_refs.as_bytes()).unwrap();
        assert!(header.head().is_err());
    }
}
