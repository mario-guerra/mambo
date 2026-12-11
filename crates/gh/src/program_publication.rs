//! MAMBO-3-48 (ADR-0012 §Decision item 5, ADR-0010 local publication
//! path): publication of a ratified program's ticket files into
//! `docs/tickets/<program-id>/` of the operator's local publication
//! target.
//!
//! Dispatch and every human surface read tickets from `docs/tickets/`, so
//! a DAG ratified only inside the evidence store is invisible to both.
//! This module closes that loop with three properties the Gate D
//! acceptance criteria name:
//!
//! 1. **Digest equality.** Every ticket's bytes are re-hashed against the
//!    digest the ratified `decomposition-tree.v1` index pins, before the
//!    target repository is touched at all. One mutated byte between
//!    ratification and publication refuses the whole publication closed
//!    ([`ProgramPublicationError::DigestMismatch`]) with nothing written.
//! 2. **Factory authorship on the local path.** The publication commit
//!    carries the fixed local-target factory identity
//!    ([`crate::publish::LOCAL_BOT_NAME`]) and extends the target's
//!    default-branch head: the published branch `mambo/<program-id>` is
//!    the operator's ordinary review-and-merge surface (ADR-0010), and
//!    the working tree and existing branches are never touched.
//! 3. **Crash safety.** The commit is a pure function of durable state —
//!    the ratified ticket bytes, the pinned tree digest, the target's
//!    base, and the Gate D consumption timestamp — so a publication
//!    re-driven after a crash converges on the *identical* commit. When
//!    the push already landed, the branch is adopted content-anchored
//!    (the SALSA-2-13 create-or-adopt precedent); when its content
//!    differs, publication refuses rather than force-writing.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use uuid::Uuid;

use crate::gitwork::{
    GitError, commit_overlay, fetch, init_repo, ls_remote_default_head, ls_remote_head,
    push_commit, remote_tree_files_skipping_gitlinks, rev_parse,
};
use crate::publish::{LOCAL_BOT_EMAIL, LOCAL_BOT_NAME, publication_branch};

/// Repository-relative root every program's published tickets live under.
pub const PROGRAM_TICKETS_ROOT: &str = "docs/tickets";

/// Where one program's ratified tickets are published.
pub fn program_tickets_dir(program_id: Uuid) -> String {
    format!("{PROGRAM_TICKETS_ROOT}/{program_id}")
}

/// The deterministic commit message of a program publication: the program
/// and the ratified artifact tree the published bytes come from.
pub fn program_publication_commit_message(program_id: Uuid, ratified_tree_digest: &str) -> String {
    format!("MAMBO program publication {program_id}\n\nratified-tree {ratified_tree_digest}")
}

/// One ticket file of the ratified decomposition artifact tree, as the
/// pinned `decomposition-tree.v1` index declares it.
#[derive(Debug, Clone)]
pub struct RatifiedTicket {
    /// The file's path inside the decomposition artifact tree.
    pub tree_path: String,
    /// The digest the ratified tree index pins for that path.
    pub declared_digest: String,
    /// The bytes recovered from the artifact store.
    pub content: Vec<u8>,
}

/// One published ticket file: its repository-relative path and the digest
/// of the published bytes (equal to the ratified digest by construction).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedTicket {
    /// Repository-relative path under [`program_tickets_dir`].
    pub path: String,
    /// The published bytes' digest.
    pub digest: String,
}

/// The durable facts of one program publication.
#[derive(Debug, Clone)]
pub struct ProgramPublication {
    /// The publication branch (`mambo/<program-id>`).
    pub branch: String,
    /// The base commit the publication branch extends.
    pub base: String,
    /// The publication commit.
    pub head_sha: String,
    /// True when an existing identical publication branch was adopted
    /// without any ref update (the crash-replay path).
    pub adopted: bool,
    /// The published ticket files, lexically ordered.
    pub tickets: Vec<PublishedTicket>,
}

/// Why a program publication did not happen.
#[derive(Debug)]
pub enum ProgramPublicationError {
    /// A prerequisite refused before anything was written.
    Refused(String),
    /// A ticket's bytes do not hash to the digest the ratified tree pins:
    /// the artifact was mutated between ratification and publication.
    DigestMismatch {
        /// The artifact-tree path of the offending file.
        tree_path: String,
        /// The digest the ratified tree index pins.
        declared: String,
        /// The digest the presented bytes actually hash to.
        actual: String,
    },
    /// The publication branch exists with different published content.
    Conflict(String),
    /// A git invocation failed.
    Git(GitError),
    /// A local filesystem operation failed.
    Io(String),
}

impl std::fmt::Display for ProgramPublicationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(message) => write!(formatter, "{message}"),
            Self::DigestMismatch {
                tree_path,
                declared,
                actual,
            } => write!(
                formatter,
                "ratified ticket {tree_path} hashes to {actual} but the ratified tree pins \
                 {declared}; refusing to publish mutated bytes"
            ),
            Self::Conflict(message) => write!(formatter, "{message}"),
            Self::Git(error) => write!(formatter, "{error}"),
            Self::Io(message) => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for ProgramPublicationError {}

/// Publishes the ratified ticket files of `program_id` into
/// `docs/tickets/<program-id>/` of the local target `repository`.
///
/// `ratified_at` is the Gate D consumption instant recovered from the
/// evidence chain — never a fresh clock read: it pins the commit's author
/// and committer dates, which is what makes a re-driven publication
/// converge on the identical commit (§2.3).
///
/// Every refusal happens before the target is mutated, and the only
/// possible mutation is the non-forced creation of `mambo/<program-id>`.
pub fn publish_program_tickets(
    repository: &Path,
    program_id: Uuid,
    ratified_tree_digest: &str,
    tickets: &[RatifiedTicket],
    ratified_at: DateTime<Utc>,
) -> Result<ProgramPublication, ProgramPublicationError> {
    let remote_url = repository.to_str().ok_or_else(|| {
        ProgramPublicationError::Refused(format!(
            "local publication target {} is not valid UTF-8",
            repository.display()
        ))
    })?;
    // Digest equality first (§2.2): mutated bytes never reach a work tree,
    // let alone the target.
    let published = published_files(program_id, tickets)?;
    let paths: Vec<String> = published.keys().cloned().collect();

    let workdir =
        tempfile::tempdir().map_err(|error| ProgramPublicationError::Io(error.to_string()))?;
    let work = workdir.path();
    init_repo(work).map_err(ProgramPublicationError::Git)?;

    let branch = publication_branch(program_id);
    // Create-or-adopt, anchored on the published content: a landed push
    // from a crashed run is adopted, a divergent branch refuses.
    if let Some(head) =
        ls_remote_head(work, remote_url, &branch, None).map_err(ProgramPublicationError::Git)?
    {
        fetch(work, remote_url, &format!("refs/heads/{branch}"), None)
            .map_err(ProgramPublicationError::Git)?;
        let existing = enumerate_published(work, &head, program_id)?;
        let expected: BTreeMap<String, Vec<u8>> = published
            .iter()
            .map(|(path, ticket)| (path.clone(), ticket.content.clone()))
            .collect();
        if existing != expected {
            return Err(ProgramPublicationError::Conflict(format!(
                "publication branch {branch} exists at {head} with different \
                 {}/ content; refusing to touch it",
                program_tickets_dir(program_id)
            )));
        }
        return Ok(ProgramPublication {
            branch,
            base: parent_of(work, &head)?,
            head_sha: head,
            adopted: true,
            tickets: published_tickets(&published),
        });
    }

    // No publication branch yet: build it on the target's default head.
    if ls_remote_default_head(work, remote_url, None)
        .map_err(ProgramPublicationError::Git)?
        .is_none()
    {
        return Err(ProgramPublicationError::Refused(format!(
            "local publication target {remote_url} holds no commit; the publication branch \
             needs a base to extend"
        )));
    }
    fetch(work, remote_url, "HEAD", None).map_err(|error| {
        ProgramPublicationError::Git(GitError(format!(
            "the publication base could not be fetched: {error}"
        )))
    })?;
    let base = rev_parse(work, "FETCH_HEAD").map_err(ProgramPublicationError::Git)?;

    for (path, ticket) in &published {
        let file = work.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| ProgramPublicationError::Io(error.to_string()))?;
        }
        std::fs::write(&file, &ticket.content)
            .map_err(|error| ProgramPublicationError::Io(error.to_string()))?;
    }
    let commit = commit_overlay(
        work,
        &base,
        &paths,
        LOCAL_BOT_NAME,
        LOCAL_BOT_EMAIL,
        &program_publication_commit_message(program_id, ratified_tree_digest),
        &ratified_at.to_rfc3339_opts(SecondsFormat::Secs, true),
    )
    .map_err(ProgramPublicationError::Git)?;
    push_commit(work, remote_url, &commit, &branch, None).map_err(ProgramPublicationError::Git)?;
    Ok(ProgramPublication {
        branch,
        base,
        head_sha: commit,
        adopted: false,
        tickets: published_tickets(&published),
    })
}

/// Digest-checks every ratified ticket and maps it to its published path.
/// Fails closed on a mutated byte, an unusable file name, and any two
/// tickets competing for one published path.
fn published_files(
    program_id: Uuid,
    tickets: &[RatifiedTicket],
) -> Result<BTreeMap<String, &RatifiedTicket>, ProgramPublicationError> {
    if tickets.is_empty() {
        return Err(ProgramPublicationError::Refused(
            "the ratified tree declares no ticket files; nothing to publish".to_owned(),
        ));
    }
    let directory = program_tickets_dir(program_id);
    let mut published: BTreeMap<String, &RatifiedTicket> = BTreeMap::new();
    for ticket in tickets {
        let actual = artifact_store::digest(&ticket.content);
        if actual != ticket.declared_digest {
            return Err(ProgramPublicationError::DigestMismatch {
                tree_path: ticket.tree_path.clone(),
                declared: ticket.declared_digest.clone(),
                actual,
            });
        }
        let name = ticket.tree_path.rsplit('/').next().unwrap_or_default();
        if name.is_empty() || name == "." || name == ".." || name.contains('\\') {
            return Err(ProgramPublicationError::Refused(format!(
                "ratified ticket path {} has no publishable file name",
                ticket.tree_path
            )));
        }
        if published
            .insert(format!("{directory}/{name}"), ticket)
            .is_some()
        {
            return Err(ProgramPublicationError::Refused(format!(
                "two ratified tickets publish to {directory}/{name}; refusing an ambiguous \
                 publication"
            )));
        }
    }
    Ok(published)
}

fn published_tickets(published: &BTreeMap<String, &RatifiedTicket>) -> Vec<PublishedTicket> {
    published
        .iter()
        .map(|(path, ticket)| PublishedTicket {
            path: path.clone(),
            digest: ticket.declared_digest.clone(),
        })
        .collect()
}

/// The program's published files as they exist in a fetched commit.
fn enumerate_published(
    work: &Path,
    commit: &str,
    program_id: Uuid,
) -> Result<BTreeMap<String, Vec<u8>>, ProgramPublicationError> {
    let prefix = format!("{}/", program_tickets_dir(program_id));
    // Gitlink-skipping: overlay commits sit on the operator's base tree,
    // which may carry submodule pointers; only docs/tickets/** blobs are
    // compared here.
    let files = remote_tree_files_skipping_gitlinks(work, commit).map_err(|error| {
        ProgramPublicationError::Conflict(format!(
            "existing publication {commit} cannot be content-verified: {error}"
        ))
    })?;
    Ok(files
        .into_iter()
        .filter(|file| file.path.starts_with(&prefix))
        .map(|file| (file.path, file.content))
        .collect())
}

/// The first parent of an adopted publication commit — the base it was
/// built on, reported for operator review instructions.
fn parent_of(work: &Path, commit: &str) -> Result<String, ProgramPublicationError> {
    rev_parse(work, &format!("{commit}^")).map_err(ProgramPublicationError::Git)
}
