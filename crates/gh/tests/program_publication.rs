//! MAMBO-3-48: Gate D ticket publication against a temporary local
//! publication target — digest equality, factory authorship, and crash
//! convergence. No database, no network, no scanner binaries: the
//! publication of ratified ticket bytes is pure git plumbing over a
//! temporary path remote.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{TimeZone, Utc};
use gh::program_publication::{
    ProgramPublicationError, RatifiedSpec, RatifiedTicket, StandingRuling,
    program_publication_commit_message, program_spec_path, program_tickets_dir,
    publish_program_tickets,
};
use gh::publish::publication_branch;
use uuid::Uuid;

const PROGRAM_ID: &str = "01900000-0000-7000-8000-000000000348";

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
        .expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A bare local publication target seeded with a `main` holding one file;
/// returns `(bare path, base sha)`.
fn seeded_target(root: &Path) -> (std::path::PathBuf, String) {
    let bare = root.join("publish.git");
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    git(&seed, &["init", "-q", "--initial-branch=main"]);
    std::fs::write(seed.join("README.md"), "# operator repository\n").unwrap();
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "seed"]);
    git(
        &seed,
        &["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"],
    );
    // A bare repository's HEAD must name the seeded branch for the
    // publication base probe, exactly as an operator's clone does.
    git(
        root,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "symbolic-ref",
            "HEAD",
            "refs/heads/main",
        ],
    );
    (bare, git(&seed, &["rev-parse", "HEAD"]))
}

/// The ratified ticket corpus, shaped like the SALSA-3-35 decomposition
/// artifact tree: `tickets/<id>.md` files pinned by their CAS digests.
fn ratified_tickets() -> Vec<RatifiedTicket> {
    ["MAMBO-839-001", "MAMBO-839-002", "MAMBO-839-003"]
        .into_iter()
        .map(|id| {
            let content = format!("# {id}\n\nFixture ticket body.\n").into_bytes();
            RatifiedTicket {
                tree_path: format!("tickets/{id}.md"),
                declared_digest: artifact_store::digest(&content),
                content,
            }
        })
        .collect()
}

fn program_id() -> Uuid {
    Uuid::parse_str(PROGRAM_ID).unwrap()
}

fn ratified_at() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 8, 17, 30, 0).unwrap()
}

/// The published tickets of `commit`, read straight out of the target.
fn published_in(bare: &Path, commit: &str) -> BTreeMap<String, String> {
    let listing = git(
        bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "ls-tree",
            "-r",
            "--name-only",
            commit,
        ],
    );
    listing
        .lines()
        .filter(|path| path.starts_with(&format!("{}/", program_tickets_dir(program_id()))))
        .map(|path| {
            let body = git(
                bare,
                &[
                    "--git-dir",
                    bare.to_str().unwrap(),
                    "show",
                    &format!("{commit}:{path}"),
                ],
            );
            (path.to_owned(), body)
        })
        .collect()
}

fn workdir(label: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "program_publication_{label}_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ---------------------------------------------------------------------
// AC1 (publication shape): the ratified tickets land under
// docs/tickets/<program-id>/ in a factory-authored commit, byte-identical
// to the ratified artifact, without disturbing the base.
// ---------------------------------------------------------------------

#[test]
fn ratified_tickets_are_published_factory_authored_with_matching_digests() {
    let root = workdir("publish");
    let (bare, base) = seeded_target(&root);
    let tickets = ratified_tickets();

    let publication = publish_program_tickets(
        &bare,
        program_id(),
        "sha256:ratified-tree",
        &tickets,
        None,
        &[],
        ratified_at(),
    )
    .expect("the ratified tickets publish");

    assert_eq!(publication.branch, publication_branch(program_id()));
    assert_eq!(publication.base, base);
    assert!(!publication.adopted, "a first publication pushes");

    // The published bytes equal the ratified artifact bytes, digest for
    // digest, under docs/tickets/<program-id>/.
    let published = published_in(&bare, &publication.head_sha);
    assert_eq!(published.len(), tickets.len());
    for ticket in &tickets {
        let path = format!(
            "{}/{}",
            program_tickets_dir(program_id()),
            ticket.tree_path.rsplit('/').next().unwrap()
        );
        let body = published.get(&path).unwrap_or_else(|| {
            panic!(
                "ticket {} is published at {path}: {published:?}",
                ticket.tree_path
            )
        });
        assert_eq!(
            artifact_store::digest(format!("{body}\n").as_bytes()),
            ticket.declared_digest,
            "published {path} digest equals the ratified digest"
        );
    }
    assert_eq!(
        publication
            .tickets
            .iter()
            .map(|ticket| ticket.digest.clone())
            .collect::<Vec<_>>()
            .len(),
        3
    );

    // Factory authorship, on a branch parented at the operator's base,
    // with the base content untouched.
    let identity = git(
        &bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "show",
            "-s",
            "--format=%an%n%ae%n%cn%n%ce",
            &publication.head_sha,
        ],
    );
    let identity: Vec<&str> = identity.lines().collect();
    assert_eq!(
        identity,
        vec![
            "mambo-factory",
            "mambo-factory@localhost",
            "mambo-factory",
            "mambo-factory@localhost"
        ]
    );
    let message = git(
        &bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "show",
            "-s",
            "--format=%B",
            &publication.head_sha,
        ],
    );
    assert!(
        message.contains(&program_publication_commit_message(
            program_id(),
            "sha256:ratified-tree"
        )),
        "the commit message pins the ratified tree: {message}"
    );
    let readme = git(
        &bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "show",
            &format!("{}:README.md", publication.head_sha),
        ],
    );
    assert_eq!(readme, "# operator repository");
    assert_eq!(
        git(
            &bare,
            &[
                "--git-dir",
                bare.to_str().unwrap(),
                "rev-parse",
                "refs/heads/main"
            ]
        ),
        base,
        "the operator's main is never touched"
    );

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------
// AC2: a mutated artifact byte between ratification and publish is
// refused by the digest check, fail closed.
// ---------------------------------------------------------------------

#[test]
fn a_mutated_ticket_byte_refuses_the_publication_with_nothing_written() {
    let root = workdir("mutated");
    let (bare, base) = seeded_target(&root);
    let mut tickets = ratified_tickets();
    // The ratified digest still pins the original bytes; one byte of the
    // recovered content is flipped, as a tampered store read would be.
    let mutated = tickets[1].content.clone();
    tickets[1].content = {
        let mut bytes = mutated;
        bytes.push(b'!');
        bytes
    };

    let error = publish_program_tickets(
        &bare,
        program_id(),
        "sha256:ratified-tree",
        &tickets,
        None,
        &[],
        ratified_at(),
    )
    .expect_err("mutated ratified bytes are refused");

    match &error {
        ProgramPublicationError::DigestMismatch {
            tree_path,
            declared,
            actual,
        } => {
            assert_eq!(tree_path, "tickets/MAMBO-839-002.md");
            assert_eq!(declared, &tickets[1].declared_digest);
            assert_ne!(actual, declared);
        }
        other => panic!("expected a digest mismatch, got {other}"),
    }
    assert!(
        error
            .to_string()
            .contains("refusing to publish mutated bytes"),
        "the refusal is explicit: {error}"
    );

    // Fail closed: no publication branch, no ref movement at all.
    let refs = git(
        &bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "for-each-ref",
            "--format=%(refname) %(objectname)",
        ],
    );
    assert_eq!(
        refs,
        format!("refs/heads/main {base}"),
        "nothing was written"
    );

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------
// AC3: replay/crash convergence — re-driving publication after a
// simulated partial publish yields the identical commit, not a duplicate.
// ---------------------------------------------------------------------

#[test]
fn re_driving_publication_converges_on_the_identical_commit() {
    let root = workdir("replay");
    let (bare, base) = seeded_target(&root);
    let tickets = ratified_tickets();
    let publish = || {
        publish_program_tickets(
            &bare,
            program_id(),
            "sha256:ratified-tree",
            &tickets,
            None,
            &[],
            ratified_at(),
        )
        .expect("publication")
    };

    let first = publish();
    assert!(!first.adopted);

    // (a) The crash window after the ref update: the publication landed
    //     but the run died before recording it. Re-driving adopts the
    //     existing branch — same commit, no second ref write.
    let replayed = publish();
    assert!(replayed.adopted, "the landed publication is adopted");
    assert_eq!(replayed.head_sha, first.head_sha);
    assert_eq!(replayed.base, first.base);
    assert_eq!(replayed.tickets, first.tickets);

    // (b) The crash window before the ref update: the publication was
    //     derived but never landed. Re-driving re-derives it from the
    //     same durable state and pushes the *identical* commit.
    git(
        &bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "update-ref",
            "-d",
            &format!("refs/heads/{}", first.branch),
        ],
    );
    let redriven = publish();
    assert!(!redriven.adopted, "the lost publication is re-pushed");
    assert_eq!(
        redriven.head_sha, first.head_sha,
        "the publication commit is a pure function of durable state"
    );

    // Never a duplicate or divergent commit: exactly one publication
    // commit sits on top of the operator's base.
    let revisions = git(
        &bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "rev-list",
            &format!("{base}..refs/heads/{}", first.branch),
        ],
    );
    assert_eq!(revisions, first.head_sha, "exactly one publication commit");

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------
// A5 (spec co-publication): the ratified architect-stage spec lands at
// docs/tickets/<program-id>/spec.md, byte-identical to the stage
// artifact, in the same factory-authored commit as the tickets.
// ---------------------------------------------------------------------

#[test]
fn the_architect_spec_is_co_published_verbatim_beside_the_tickets() {
    let root = workdir("spec");
    let (bare, _) = seeded_target(&root);
    let tickets = ratified_tickets();
    let spec_body = "# Architecture spec\n\nThe ratified design the tickets implement.\n";
    let spec = RatifiedSpec {
        digest: artifact_store::digest(spec_body.as_bytes()),
        content: spec_body.as_bytes().to_vec(),
    };

    let publication = publish_program_tickets(
        &bare,
        program_id(),
        "sha256:ratified-tree",
        &tickets,
        Some(&spec),
        &[],
        ratified_at(),
    )
    .expect("the tickets and spec publish");

    let published = published_in(&bare, &publication.head_sha);
    assert_eq!(published.len(), tickets.len() + 1);
    let spec_at = program_spec_path(program_id());
    assert_eq!(
        format!("{}\n", published.get(&spec_at).expect("spec published")),
        spec_body,
        "the published spec is the verbatim stage artifact"
    );
    assert_eq!(
        publication.spec.as_ref().map(|spec| spec.path.as_str()),
        Some(spec_at.as_str())
    );
    assert_eq!(
        publication.spec.as_ref().map(|published| &published.digest),
        Some(&spec.digest),
        "the narrated spec digest is the CAS digest of the stage artifact"
    );

    // A re-drive with the identical surface adopts, never duplicates.
    let replayed = publish_program_tickets(
        &bare,
        program_id(),
        "sha256:ratified-tree",
        &tickets,
        Some(&spec),
        &[],
        ratified_at(),
    )
    .expect("the re-drive adopts");
    assert!(replayed.adopted);
    assert_eq!(replayed.head_sha, publication.head_sha);

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------
// A5 (standing rulings): republication with rulings EXTENDS the
// publication branch with a new commit whose member tickets carry the
// rulings verbatim; the originally ratified bytes stay in the branch
// history and the operator's base is never rewritten.
// ---------------------------------------------------------------------

#[test]
fn republication_folds_standing_rulings_and_extends_the_branch() {
    let root = workdir("rulings");
    let (bare, base) = seeded_target(&root);
    let tickets = ratified_tickets();
    let first = publish_program_tickets(
        &bare,
        program_id(),
        "sha256:ratified-tree",
        &tickets,
        None,
        &[],
        ratified_at(),
    )
    .expect("the initial publication");

    // An operator REJECTED disposition lands for member 002; the
    // republication folds it into that member's published ticket.
    let ruling_text = "Do not re-raise question 3: the schema is frozen; extend the adapter.\n";
    let ruling = StandingRuling {
        member_id: "MAMBO-839-002".to_owned(),
        disposition_digest: artifact_store::digest(ruling_text.as_bytes()),
        text: ruling_text.to_owned(),
    };

    let second = publish_program_tickets(
        &bare,
        program_id(),
        "sha256:ratified-tree",
        &tickets,
        None,
        std::slice::from_ref(&ruling),
        ratified_at(),
    )
    .expect("the republication");

    // A changed surface is a NEW commit extending the branch — never a
    // force-write, never a refusal of the operator's standing rulings.
    assert!(!second.adopted);
    assert_ne!(second.head_sha, first.head_sha);
    assert_eq!(
        second.base, first.head_sha,
        "the republication extends the existing publication"
    );
    let parent = git(
        &bare,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "rev-parse",
            &format!("{}^", second.head_sha),
        ],
    );
    assert_eq!(parent, first.head_sha, "branch history is preserved");

    // The folded ticket quotes the ruling verbatim with its digest; the
    // other members are byte-identical to the ratified artifact.
    let published = published_in(&bare, &second.head_sha);
    let folded_path = format!("{}/MAMBO-839-002.md", program_tickets_dir(program_id()));
    let folded = published.get(&folded_path).expect("folded ticket");
    assert!(folded.starts_with("# MAMBO-839-002\n\nFixture ticket body."));
    assert!(folded.contains("## Standing rulings"));
    assert!(folded.contains(ruling_text.trim_end()));
    assert!(folded.contains(&ruling.disposition_digest));
    let untouched_path = format!("{}/MAMBO-839-001.md", program_tickets_dir(program_id()));
    assert_eq!(
        artifact_store::digest(format!("{}\n", published[&untouched_path]).as_bytes()),
        tickets[0].declared_digest,
        "members without rulings stay ratified-byte-identical"
    );

    // The publication report cites the fold's provenance.
    assert_eq!(second.rulings.len(), 1);
    assert_eq!(second.rulings[0].member_id, "MAMBO-839-002");
    assert_eq!(
        second.rulings[0].disposition_digest,
        ruling.disposition_digest
    );

    // Re-driving the SAME republication adopts the extended head.
    let replayed = publish_program_tickets(
        &bare,
        program_id(),
        "sha256:ratified-tree",
        &tickets,
        None,
        std::slice::from_ref(&ruling),
        ratified_at(),
    )
    .expect("the re-drive adopts");
    assert!(replayed.adopted);
    assert_eq!(replayed.head_sha, second.head_sha);

    // The ratified bytes remain reachable in the branch history, and the
    // operator's main never moved.
    let original = published_in(&bare, &first.head_sha);
    assert_eq!(
        artifact_store::digest(format!("{}\n", original[&folded_path]).as_bytes()),
        tickets[1].declared_digest,
        "the pre-fold ratified surface stays in history"
    );
    assert_eq!(
        git(
            &bare,
            &[
                "--git-dir",
                bare.to_str().unwrap(),
                "rev-parse",
                "refs/heads/main"
            ]
        ),
        base,
        "the operator's main is never touched"
    );

    std::fs::remove_dir_all(&root).ok();
}
