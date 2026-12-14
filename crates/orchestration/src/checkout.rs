//! Deterministic alignment of the pinned checkout clone to a planning
//! request's pinned commit (gap #59).
//!
//! Intake pins a commit sha from the product repository, but the
//! context-snapshot stage reads the working tree of a separate checkout
//! clone that nothing advances automatically. This module closes that gap:
//! before any filesystem read, the clone is fetched (only on a miss, the
//! pinned commit is immutable) and force-checked-out, detached, at exactly
//! the pinned sha. Every failure is an operator-readable message naming the
//! operation, the path, and the sha, never a bare OS error.

use std::path::Path;
use std::process::{Command, Output};

/// Aligns `pinned_checkout` to the commit pinned in the request's primary
/// `target_refs` entry (`<repo>@<40-hex-sha>`). The first entry is the
/// primary target by house convention: `mambo plan` puts the planned repo
/// first, the program workflow reads its epic from `targets[0]`, and
/// execution admission validates a sole target.
///
/// Steps: refuse unless `pinned_checkout/.git` exists (this function must
/// never touch any other directory), probe for the pinned commit, fetch
/// from `origin` only when the probe misses, re-probe, then
/// `checkout --detach --force` so no branch pointer moves.
pub(crate) fn align_pinned_checkout(
    pinned_checkout: &Path,
    target_refs: &[String],
) -> Result<(), String> {
    let sha = pinned_sha(target_refs)?;
    if !pinned_checkout.join(".git").exists() {
        return Err(format!(
            "pinned-checkout alignment refused: {} has no .git entry, so it is not the \
             git clone this stage is allowed to touch (pinned commit {sha})",
            pinned_checkout.display()
        ));
    }
    if !commit_exists(pinned_checkout, sha)? {
        let fetch = run_git(
            pinned_checkout,
            "fetch from origin",
            &["fetch", "--quiet", "origin"],
        )?;
        if !fetch.status.success() {
            return Err(format!(
                "pinned-checkout alignment failed: `git fetch origin` in {} exited with \
                 {}: {}",
                pinned_checkout.display(),
                fetch.status,
                String::from_utf8_lossy(&fetch.stderr).trim()
            ));
        }
        if !commit_exists(pinned_checkout, sha)? {
            return Err(format!(
                "pinned-checkout alignment failed: pinned commit {sha} is absent from {} \
                 even after `git fetch origin`; the clone's origin does not contain the \
                 commit intake pinned",
                pinned_checkout.display()
            ));
        }
    }
    let checkout = run_git(
        pinned_checkout,
        "check out the pinned commit",
        &["checkout", "--detach", "--force", sha],
    )?;
    if !checkout.status.success() {
        return Err(format!(
            "pinned-checkout alignment failed: `git checkout --detach --force {sha}` in \
             {} exited with {}: {}",
            pinned_checkout.display(),
            checkout.status,
            String::from_utf8_lossy(&checkout.stderr).trim()
        ));
    }
    Ok(())
}

/// Re-pins a prior `<repo>@<sha>` target ref at the CURRENT head of the
/// checkout clone's origin — the product repository intake pins from — for
/// the answer-in-place plan resume (gap #74): the operator may have amended
/// the ticket or landed commits since the escalation, so the resumed run
/// revises against a fresh pin instead of the stale one. `ls-remote origin
/// HEAD` asks the origin itself, so no local ref in the clone can go stale
/// under this read.
pub(crate) fn fresh_head_target_ref(
    pinned_checkout: &Path,
    prior_target_ref: &str,
) -> Result<String, String> {
    let (repo, _) = prior_target_ref.rsplit_once('@').ok_or_else(|| {
        format!(
            "fresh-pin derivation failed: prior target_refs entry `{prior_target_ref}` is \
             not of the form <repo>@<40-hex-sha>"
        )
    })?;
    if !pinned_checkout.join(".git").exists() {
        return Err(format!(
            "fresh-pin derivation refused: {} has no .git entry, so it is not the git \
             clone this resume is allowed to read",
            pinned_checkout.display()
        ));
    }
    let output = run_git(
        pinned_checkout,
        "read the origin HEAD",
        &["ls-remote", "origin", "HEAD"],
    )?;
    if !output.status.success() {
        return Err(format!(
            "fresh-pin derivation failed: `git ls-remote origin HEAD` in {} exited with \
             {}: {}",
            pinned_checkout.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let sha = stdout
        .split_whitespace()
        .next()
        .filter(|sha| sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| {
            format!(
                "fresh-pin derivation failed: `git ls-remote origin HEAD` in {} returned \
                 no 40-hex commit sha ({})",
                pinned_checkout.display(),
                stdout.trim()
            )
        })?;
    Ok(format!("{repo}@{sha}"))
}

/// The current head of `refs/heads/<branch>` in the local publication
/// repository, when that head is a strict DESCENDANT of `evidence_pin` —
/// so a member take builds atop operator-assist commits already landed on
/// the delivery trunk (pipeline bug #4 companion: a repair the operator
/// records on the trunk between takes is invisible to a take pinned at
/// the Gate D publication commit, and a ticket requirement that repair
/// satisfies re-fails forever). Fail-open by returning `None`: a missing
/// branch, a malformed head, a trunk equal to the pin, a diverged trunk,
/// or any git failure leaves the evidence-derived pin governing.
pub(crate) fn merged_trunk_head(
    publish_repository: &Path,
    branch: &str,
    evidence_pin: &str,
) -> Option<String> {
    let output = run_git(
        publish_repository,
        "resolve the delivery trunk head",
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let head = stdout.trim();
    if head.len() != 40 || !head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    if head == evidence_pin {
        return None;
    }
    let ancestry = run_git(
        publish_repository,
        "verify the evidence pin is contained in the trunk",
        &["merge-base", "--is-ancestor", evidence_pin, head],
    )
    .ok()?;
    ancestry.status.success().then(|| head.to_owned())
}

/// Extracts the pinned 40-hex commit sha from the primary (first)
/// `target_refs` entry, rejecting anything that is not `<repo>@<40-hex-sha>`.
fn pinned_sha(target_refs: &[String]) -> Result<&str, String> {
    let primary = target_refs.first().ok_or_else(|| {
        "pinned-checkout alignment failed: the planning request carries no target_refs \
         entry naming a pinned commit"
            .to_owned()
    })?;
    let (_, sha) = primary.rsplit_once('@').ok_or_else(|| {
        format!(
            "pinned-checkout alignment failed: target_refs entry `{primary}` is not of \
             the form <repo>@<40-hex-sha>"
        )
    })?;
    if sha.len() != 40 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!(
            "pinned-checkout alignment failed: target_refs entry `{primary}` does not \
             carry a 40-hex commit sha"
        ));
    }
    Ok(sha)
}

/// True when the pinned sha resolves to a commit object already present in
/// the clone's object store.
fn commit_exists(pinned_checkout: &Path, sha: &str) -> Result<bool, String> {
    let probe = format!("{sha}^{{commit}}");
    let output = run_git(
        pinned_checkout,
        "probe for the pinned commit",
        &["cat-file", "-e", &probe],
    )?;
    Ok(output.status.success())
}

/// Invokes git against the pinned checkout only, naming the operation and
/// the path when the process itself cannot be started.
fn run_git(pinned_checkout: &Path, operation: &str, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(pinned_checkout)
        .args(args)
        .output()
        .map_err(|error| {
            format!(
                "pinned-checkout alignment failed: could not invoke git to {operation} \
                 in {}: {error}",
                pinned_checkout.display()
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{align_pinned_checkout, fresh_head_target_ref, merged_trunk_head};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A process-unique temp directory; the timestamp alone can collide
    /// across concurrently starting tests, so a counter disambiguates.
    fn unique_dir(label: &str) -> PathBuf {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "mambo-align-{label}-{}-{unique}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create fixture directory");
        path
    }

    fn run_git<const N: usize>(path: &Path, args: [&str; N]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .output()
            .expect("run git fixture command");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn head_sha(path: &Path) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(path)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("read fixture commit");
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .expect("git output utf8")
            .trim()
            .to_owned()
    }

    fn commit_file(repo: &Path, name: &str, content: &str, message: &str) -> String {
        std::fs::write(repo.join(name), content).expect("write fixture file");
        run_git(repo, ["add", "."]);
        run_git(repo, ["commit", "-qm", message]);
        head_sha(repo)
    }

    /// An origin repository with one commit and a clone of it, mirroring the
    /// production topology (checkout clone whose origin is the product repo).
    fn origin_and_clone() -> (PathBuf, PathBuf, String) {
        let origin = unique_dir("origin");
        run_git(&origin, ["init", "-q"]);
        run_git(&origin, ["config", "user.name", "Align Test"]);
        run_git(
            &origin,
            ["config", "user.email", "align-test@example.invalid"],
        );
        let first = commit_file(&origin, "lib.rs", "pub fn v1() {}\n", "v1");
        let clone = unique_dir("clone");
        let output = Command::new("git")
            .arg("clone")
            .arg("-q")
            .arg(&origin)
            .arg(&clone)
            .output()
            .expect("clone fixture origin");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        (origin, clone, first)
    }

    fn refs(repo_at: &str) -> Vec<String> {
        vec![format!("fixture/repo@{repo_at}")]
    }

    /// A commit already present locally is checked out detached without any
    /// dependence on the remote.
    #[test]
    fn aligns_to_a_locally_present_commit() {
        let (_origin, clone, first) = origin_and_clone();
        align_pinned_checkout(&clone, &refs(&first)).expect("alignment succeeds");
        assert_eq!(head_sha(&clone), first);
        // HEAD is detached: symbolic-ref must fail.
        let symbolic = Command::new("git")
            .arg("-C")
            .arg(&clone)
            .args(["symbolic-ref", "-q", "HEAD"])
            .output()
            .expect("probe HEAD");
        assert!(!symbolic.status.success(), "HEAD must be detached");
    }

    /// A commit the clone has never seen is fetched from origin and checked
    /// out, and the working tree matches the pinned commit afterwards; this
    /// is exactly the evidence-seq-218 failure topology.
    #[test]
    fn fetches_and_aligns_to_a_commit_the_clone_has_not_seen() {
        let (origin, clone, _) = origin_and_clone();
        let second = commit_file(&origin, "lib.rs", "pub fn v2() {}\n", "v2");
        align_pinned_checkout(&clone, &refs(&second)).expect("alignment fetches and succeeds");
        assert_eq!(head_sha(&clone), second);
        let content = std::fs::read_to_string(clone.join("lib.rs")).expect("aligned tree");
        assert_eq!(content, "pub fn v2() {}\n");
    }

    /// A pinned commit that exists nowhere fails after the fetch with a
    /// message naming the sha and the clone path.
    #[test]
    fn names_the_sha_and_path_when_the_commit_exists_nowhere() {
        let (_origin, clone, _) = origin_and_clone();
        let absent = "a".repeat(40);
        let error = align_pinned_checkout(&clone, &refs(&absent)).expect_err("absent commit");
        assert!(error.contains(&absent), "names the sha: {error}");
        assert!(
            error.contains(&clone.display().to_string()),
            "names the path: {error}"
        );
        assert!(
            error.contains("git fetch origin"),
            "names the step: {error}"
        );
    }

    /// A directory without a .git entry is refused before any git command,
    /// so alignment can never operate on an arbitrary directory.
    #[test]
    fn refuses_a_directory_that_is_not_a_git_clone() {
        let plain = unique_dir("plain");
        let sha = "b".repeat(40);
        let error = align_pinned_checkout(&plain, &refs(&sha)).expect_err("not a clone");
        assert!(error.contains("has no .git entry"), "{error}");
        assert!(error.contains(&plain.display().to_string()), "{error}");
    }

    /// The fresh pin tracks the ORIGIN's head, not the clone's: a commit
    /// landed on origin after the clone last fetched is still what the
    /// resume pins (gap #74).
    #[test]
    fn fresh_pin_reads_the_origin_head_not_the_stale_clone() {
        let (origin, clone, first) = origin_and_clone();
        let second = commit_file(&origin, "lib.rs", "pub fn v2() {}\n", "v2");
        let prior = format!("fixture/repo@{first}");
        let fresh = fresh_head_target_ref(&clone, &prior).expect("fresh pin derives");
        assert_eq!(fresh, format!("fixture/repo@{second}"));
    }

    /// A prior ref without `@sha` and a non-clone directory are both
    /// refused with the offending input named.
    #[test]
    fn fresh_pin_refuses_malformed_input_and_non_clones() {
        let (_origin, clone, first) = origin_and_clone();
        let no_sha = fresh_head_target_ref(&clone, "fixture/repo").expect_err("missing @sha");
        assert!(no_sha.contains("fixture/repo"), "{no_sha}");
        let plain = unique_dir("fresh-plain");
        let not_clone = fresh_head_target_ref(&plain, &format!("fixture/repo@{first}"))
            .expect_err("not a clone");
        assert!(not_clone.contains("has no .git entry"), "{not_clone}");
    }

    /// target_refs entries that do not carry a 40-hex sha are rejected with
    /// the offending entry named, and an empty list is its own clear error.
    #[test]
    fn rejects_unparseable_target_refs() {
        let (_origin, clone, _) = origin_and_clone();
        let no_sha =
            align_pinned_checkout(&clone, &["fixture/repo".to_owned()]).expect_err("missing @sha");
        assert!(no_sha.contains("fixture/repo"), "{no_sha}");
        let short =
            align_pinned_checkout(&clone, &refs("0123456789abcdef")).expect_err("short sha");
        assert!(short.contains("40-hex"), "{short}");
        let empty = align_pinned_checkout(&clone, &[]).expect_err("empty target_refs");
        assert!(empty.contains("no target_refs"), "{empty}");
    }

    /// A repository on an explicitly named trunk branch, for the
    /// trunk-head probe (host git may default `init` to any branch name).
    fn trunk_repo() -> (PathBuf, String) {
        let repo = unique_dir("trunk");
        run_git(&repo, ["init", "-q", "-b", "main"]);
        run_git(&repo, ["config", "user.name", "Trunk Test"]);
        run_git(
            &repo,
            ["config", "user.email", "trunk-test@example.invalid"],
        );
        let first = commit_file(&repo, "lib.rs", "pub fn v1() {}\n", "v1");
        (repo, first)
    }

    /// The trunk head is adopted only when it strictly descends from the
    /// evidence pin: an operator-assist commit on the trunk fast-forwards
    /// the pin, an up-to-date pin returns None, and a diverged pin (a
    /// commit the trunk does not contain) returns None.
    #[test]
    fn trunk_head_fast_forwards_only_a_contained_pin() {
        let (repo, first) = trunk_repo();
        // Pin == head: nothing to fast-forward.
        assert_eq!(merged_trunk_head(&repo, "main", &first), None);
        // An operator-assist commit lands on the trunk after the pin.
        let second = commit_file(&repo, "lib.rs", "pub fn v2() {}\n", "operator assist");
        assert_eq!(
            merged_trunk_head(&repo, "main", &first),
            Some(second.clone())
        );
        // A pin the trunk does not contain never fast-forwards.
        run_git(&repo, ["checkout", "-qb", "side", &first]);
        let diverged = commit_file(&repo, "lib.rs", "pub fn v3() {}\n", "diverged");
        run_git(&repo, ["checkout", "-q", "main"]);
        assert_eq!(merged_trunk_head(&repo, "main", &diverged), None);
        // A branch the repository does not have fails open.
        assert_eq!(merged_trunk_head(&repo, "no-such-branch", &first), None);
    }
}
