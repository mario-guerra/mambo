//! SALSA-3-06: the read-only branch-planning phase of `salsa publish
//! --dry-run` — guard parity with real admission and zero target
//! mutations, proven against real local Git remotes.
//!
//! Like `local_publication.rs`, these tests need no database, no network,
//! and no scanner binaries: every fixture's changed set against the
//! pinned base is empty (so the secret and dependency guards
//! short-circuit without spawning anything), or admission refuses before
//! the scanners run. Delta rendering over non-empty changed sets is
//! covered by the pure [`file_delta`] tests, which touch no scanner.

use std::path::Path;

use gh::archive::{FileMode, TreeFile, ValidatedTree, canonical_tree_digest};
use gh::publish::{
    BranchAction, BranchPlan, PublishError, admit_and_push_branch, file_delta, plan_branch,
    publication_branch,
};
use gh::scan::ScannerConfig;
use uuid::Uuid;

// ---------------------------------------------------------------------
// Fixtures (mirroring local_publication.rs).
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

fn run_plan(
    request_id: Uuid,
    target: &Path,
    base_sha: &str,
    tree: &ValidatedTree,
    digest: &str,
) -> Result<BranchPlan, PublishError> {
    plan_branch(
        request_id,
        target.to_str().unwrap(),
        None,
        base_sha,
        tree,
        digest,
        &scanners(),
    )
}

const SEED: &[(&str, &str)] = &[("README.md", "# seed\n"), ("src.rs", "fn main() {}\n")];

// ---------------------------------------------------------------------
// Read-only branch-plan phase: parity and zero mutations.
// ---------------------------------------------------------------------

#[test]
fn planning_a_fresh_branch_reports_push_and_mutates_nothing() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let before = refs_of(&bare);

    let request_id = Uuid::now_v7();
    let (tree, digest) = tree_of(SEED);
    let plan = run_plan(request_id, &bare, &base_sha, &tree, &digest).unwrap();

    assert!(matches!(plan.action, BranchAction::Push), "{:?}", plan);
    // The pinned base is enumerated for the delta.
    let mut base_paths: Vec<&str> = plan
        .base_files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    base_paths.sort_unstable();
    assert_eq!(base_paths, ["README.md", "src.rs"]);
    // No branch exists and every ref is byte-identical: the plan phase
    // never pushes.
    assert_eq!(refs_of(&bare), before, "a dry-run must mutate nothing");
}

#[test]
fn planning_over_an_existing_identical_branch_reports_adoption() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let request_id = Uuid::now_v7();
    let (tree, digest) = tree_of(SEED);

    // A real publication creates the branch; the dry-run then reports
    // adoption without a ref update.
    let outcome = admit_and_push_branch(
        request_id,
        bare.to_str().unwrap(),
        None,
        &base_sha,
        &tree,
        &digest,
        &digest,
        "salsa-factory",
        "salsa-factory@localhost",
        &scanners(),
    )
    .unwrap();
    let before = refs_of(&bare);

    let plan = run_plan(request_id, &bare, &base_sha, &tree, &digest).unwrap();
    match plan.action {
        BranchAction::Adopt { head_sha } => assert_eq!(head_sha, outcome.head_sha),
        BranchAction::Push => panic!("identical content must be reported as adoption"),
    }
    assert_eq!(refs_of(&bare), before, "a dry-run must mutate nothing");
}

#[test]
fn planning_over_a_divergent_branch_fails_closed_without_mutation() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let request_id = Uuid::now_v7();
    let branch = publication_branch(request_id);

    // Someone already holds salsa/<request-id> with different content.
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
    let before = refs_of(&bare);

    let (tree, digest) = tree_of(SEED);
    let error = run_plan(request_id, &bare, &base_sha, &tree, &digest).unwrap_err();
    assert!(matches!(error, PublishError::Conflict(_)), "{error}");
    assert_eq!(refs_of(&bare), before, "a conflict must mutate nothing");
}

#[test]
fn planning_surfaces_the_deletion_guard_refusal_without_mutation() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("target.git");
    let base_sha = seeded_bare_target(&bare, &root.path().join("seed"), SEED);
    let before = refs_of(&bare);

    // The result tree silently drops src.rs: the SALSA-3-05 guard refuses
    // with its real diagnostic, exactly as a real publication would.
    let (tree, digest) = tree_of(&[("README.md", "# seed\n")]);
    let error = run_plan(Uuid::now_v7(), &bare, &base_sha, &tree, &digest).unwrap_err();
    match &error {
        PublishError::Admission(detail) => {
            assert!(detail.contains("src.rs [deletion]"), "{detail}");
        }
        other => panic!("expected an admission refusal, got {other:?}"),
    }
    assert_eq!(refs_of(&bare), before, "a refusal must mutate nothing");
}

// ---------------------------------------------------------------------
// The pure file-level delta.
// ---------------------------------------------------------------------

#[test]
fn file_delta_classifies_adds_modifies_mode_changes_and_deletes() {
    let base = [
        TreeFile {
            path: "kept.txt".to_owned(),
            mode: FileMode::Regular,
            content: b"same\n".to_vec(),
        },
        TreeFile {
            path: "changed.txt".to_owned(),
            mode: FileMode::Regular,
            content: b"before\n".to_vec(),
        },
        TreeFile {
            path: "promoted.sh".to_owned(),
            mode: FileMode::Regular,
            content: b"#!/bin/sh\n".to_vec(),
        },
        TreeFile {
            path: "removed.txt".to_owned(),
            mode: FileMode::Regular,
            content: b"gone\n".to_vec(),
        },
    ];
    let tree = ValidatedTree {
        files: vec![
            TreeFile {
                path: "kept.txt".to_owned(),
                mode: FileMode::Regular,
                content: b"same\n".to_vec(),
            },
            TreeFile {
                path: "changed.txt".to_owned(),
                mode: FileMode::Regular,
                content: b"after\n".to_vec(),
            },
            TreeFile {
                path: "promoted.sh".to_owned(),
                mode: FileMode::Executable,
                content: b"#!/bin/sh\n".to_vec(),
            },
            TreeFile {
                path: "new.txt".to_owned(),
                mode: FileMode::Regular,
                content: b"fresh\n".to_vec(),
            },
        ],
    };
    let delta = file_delta(&base, &tree);
    assert_eq!(delta.adds, ["new.txt"]);
    assert_eq!(delta.modifies, ["changed.txt", "promoted.sh"]);
    assert_eq!(delta.deletes, ["removed.txt"]);
}

#[test]
fn file_delta_of_identical_trees_is_empty() {
    let base = [TreeFile {
        path: "a.txt".to_owned(),
        mode: FileMode::Regular,
        content: b"a\n".to_vec(),
    }];
    let tree = ValidatedTree {
        files: base.to_vec(),
    };
    let delta = file_delta(&base, &tree);
    assert!(delta.adds.is_empty() && delta.modifies.is_empty() && delta.deletes.is_empty());
}
