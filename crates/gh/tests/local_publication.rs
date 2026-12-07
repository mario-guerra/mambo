//! SALSA-3-08: the target-agnostic branch phase against local path
//! remotes — isolation, create-or-adopt, and fail-closed admission.
//!
//! These tests need no database, no network, and no scanner binaries:
//! every fixture's changed set against the pinned base is empty (so the
//! secret and dependency guards short-circuit without spawning anything),
//! or admission refuses before the scanners run.

use std::path::Path;

use gh::archive::{FileMode, TreeFile, ValidatedTree, canonical_tree_digest};
use gh::publish::{PublishError, admit_and_push_branch, publication_branch};
use gh::scan::ScannerConfig;
use uuid::Uuid;

// ---------------------------------------------------------------------
// Fixtures.
// ---------------------------------------------------------------------

fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "seed")
        .env("GIT_AUTHOR_EMAIL", "seed@example.invalid")
        .env("GIT_COMMITTER_NAME", "seed")
        .env("GIT_COMMITTER_EMAIL", "seed@example.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Serve pinned, unadvertised commits by sha, as the golden path requires
/// of the operator's target repository.
fn allow_sha_fetch(git_dir: &Path) {
    for key in [
        "uploadpack.allowAnySHA1InWant",
        "uploadpack.allowTipSHA1InWant",
    ] {
        git(
            git_dir,
            &[
                "--git-dir",
                git_dir.to_str().unwrap(),
                "config",
                key,
                "true",
            ],
        );
    }
}

/// A bare target seeded with `main` holding `files`; returns the base sha.
fn seeded_bare_target(bare: &Path, seed: &Path, files: &[(&str, &str)]) -> String {
    std::fs::create_dir_all(seed).unwrap();
    git(
        seed.parent().unwrap(),
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );
    allow_sha_fetch(bare);
    git(seed, &["init", "-q"]);
    for (path, content) in files {
        std::fs::write(seed.join(path), content).unwrap();
    }
    git(seed, &["add", "-A"]);
    git(seed, &["commit", "-q", "-m", "seed"]);
    git(
        seed,
        &["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"],
    );
    git(seed, &["rev-parse", "HEAD"])
}

fn tree_of(files: &[(&str, &str)]) -> (ValidatedTree, String) {
    let files: Vec<TreeFile> = files
        .iter()
        .map(|(path, content)| TreeFile {
            path: (*path).to_owned(),
            mode: FileMode::Regular,
            content: content.as_bytes().to_vec(),
        })
        .collect();
    let digest = canonical_tree_digest(&files);
    (ValidatedTree { files }, digest)
}

fn scanners() -> ScannerConfig {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    ScannerConfig::resolve(&repo_root).expect("scanner configuration")
}

/// Every ref of the target, as stable `sha name` lines.
fn refs_of(git_dir: &Path) -> Vec<String> {
    git(
        git_dir,
        &[
            "--git-dir",
            git_dir.to_str().unwrap(),
            "for-each-ref",
            "--format=%(objectname) %(refname)",
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

#[allow(clippy::too_many_arguments)]
fn run_branch_phase(
    request_id: Uuid,
    target: &Path,
    base_sha: &str,
    tree: &ValidatedTree,
    digest: &str,
) -> Result<gh::publish::BranchOutcome, PublishError> {
    admit_and_push_branch(
        request_id,
        target.to_str().unwrap(),
        None,
        base_sha,
        tree,
        digest,
        digest,
        "mambo-factory",
        "mambo-factory@localhost",
        &scanners(),
    )
}

const SEED: &[(&str, &str)] = &[("README.md", "# seed\n"), ("src.rs", "fn main() {}\n")];

// ---------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------

#[test]
fn a_bare_target_gains_exactly_the_publication_branch() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let before = refs_of(&bare);

    let request_id = Uuid::now_v7();
    let (tree, digest) = tree_of(SEED);
    let outcome = run_branch_phase(request_id, &bare, &base_sha, &tree, &digest).unwrap();
    assert!(outcome.pushed);

    // The only mutation is the new branch; every pre-existing ref is
    // byte-identical.
    let branch = publication_branch(request_id);
    let mut after = refs_of(&bare);
    after.retain(|line| !line.ends_with(&format!(" refs/heads/{branch}")));
    assert_eq!(after, before);

    // The branch is parented on the pinned base and authored by the fixed
    // local identity.
    let bare_str = bare.to_str().unwrap();
    let head = git(
        &bare,
        &[
            "--git-dir",
            bare_str,
            "rev-parse",
            &format!("refs/heads/{branch}"),
        ],
    );
    assert_eq!(head, outcome.head_sha);
    let parent = git(
        &bare,
        &["--git-dir", bare_str, "rev-parse", &format!("{head}^")],
    );
    assert_eq!(parent, base_sha);
    let identity = git(
        &bare,
        &[
            "--git-dir",
            bare_str,
            "show",
            "-s",
            "--format=%an <%ae>",
            &head,
        ],
    );
    assert_eq!(identity, "mambo-factory <mambo-factory@localhost>");
}

#[test]
fn a_working_clone_target_keeps_head_index_and_worktree_untouched() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("operator");
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q"]);
    for (path, content) in SEED {
        std::fs::write(work.join(path), content).unwrap();
    }
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "seed"]);
    let base_sha = git(&work, &["rev-parse", "HEAD"]);
    allow_sha_fetch(&work.join(".git"));

    // The operator has uncommitted work: a staged edit and a dirty file.
    std::fs::write(work.join("staged.txt"), "staged\n").unwrap();
    git(&work, &["add", "staged.txt"]);
    std::fs::write(work.join("README.md"), "# dirty local edit\n").unwrap();
    let head_before = git(&work, &["rev-parse", "HEAD"]);
    let status_before = git(&work, &["status", "--porcelain"]);

    let request_id = Uuid::now_v7();
    let (tree, digest) = tree_of(SEED);
    let outcome = run_branch_phase(request_id, &work, &base_sha, &tree, &digest).unwrap();
    assert!(outcome.pushed);

    // HEAD, the index, and the worktree are untouched; only the new ref
    // appeared.
    assert_eq!(git(&work, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(git(&work, &["status", "--porcelain"]), status_before);
    assert_eq!(
        std::fs::read_to_string(work.join("README.md")).unwrap(),
        "# dirty local edit\n"
    );
    let branch = publication_branch(request_id);
    assert_eq!(
        git(&work, &["rev-parse", &format!("refs/heads/{branch}")]),
        outcome.head_sha
    );
}

#[test]
fn an_existing_identical_branch_is_adopted_without_a_ref_update() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let request_id = Uuid::now_v7();
    let (tree, digest) = tree_of(SEED);

    let first = run_branch_phase(request_id, &bare, &base_sha, &tree, &digest).unwrap();
    assert!(first.pushed);
    let refs_after_first = refs_of(&bare);

    let second = run_branch_phase(request_id, &bare, &base_sha, &tree, &digest).unwrap();
    assert!(!second.pushed, "identical content must be adopted");
    assert_eq!(second.head_sha, first.head_sha);
    assert_eq!(refs_of(&bare), refs_after_first);
}

#[test]
fn a_divergent_existing_branch_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let request_id = Uuid::now_v7();
    let branch = publication_branch(request_id);

    // Someone already holds mambo/<request-id> with different content.
    let squatter = root.path().join("squatter");
    std::fs::create_dir_all(&squatter).unwrap();
    git(&squatter, &["init", "-q"]);
    std::fs::write(squatter.join("other.txt"), "different\n").unwrap();
    git(&squatter, &["add", "-A"]);
    git(&squatter, &["commit", "-q", "-m", "squat"]);
    git(
        &squatter,
        &[
            "push",
            "-q",
            bare.to_str().unwrap(),
            &format!("HEAD:refs/heads/{branch}"),
        ],
    );
    let refs_before = refs_of(&bare);

    let (tree, digest) = tree_of(SEED);
    let error = run_branch_phase(request_id, &bare, &base_sha, &tree, &digest).unwrap_err();
    assert!(matches!(error, PublishError::Conflict(_)), "{error}");
    assert_eq!(
        refs_of(&bare),
        refs_before,
        "a conflict must mutate nothing"
    );
}

#[test]
fn an_undeclared_deletion_is_refused_before_any_mutation() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let refs_before = refs_of(&bare);

    // The result tree silently drops src.rs: admission refuses before the
    // content scanners run and before anything touches the target.
    let (tree, digest) = tree_of(&[("README.md", "# seed\n")]);
    let error = run_branch_phase(Uuid::now_v7(), &bare, &base_sha, &tree, &digest).unwrap_err();
    assert!(matches!(error, PublishError::Admission(_)), "{error}");
    assert_eq!(refs_of(&bare), refs_before, "a refusal must mutate nothing");
}
