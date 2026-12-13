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
//!    (the SALSA-2-13 create-or-adopt precedent).
//!
//! Two later additions widen the published surface (hill-climbing plan
//! workstream A5), both still pure functions of durable state:
//!
//! * **Spec co-publication.** The ratified architecture spec — the
//!   document the member tickets implement — is published verbatim at
//!   `docs/tickets/<program-id>/spec.md`, digest-checked against the
//!   decomposition terminal's accepted spec artifact. Builders and
//!   planners read the published surface, so a spec that lives only in
//!   stage transcripts is invisible exactly where it is needed.
//! * **Standing-rulings folding (republication).** When the operator has
//!   recorded standing rulings for a member (the cumulative REJECTED
//!   disposition on that member's chain), a re-driven publication folds
//!   them verbatim into that member's published ticket as a trailing
//!   `## Standing rulings` section citing the disposition digests. The
//!   derived surface therefore changes, and the publication branch is
//!   EXTENDED with a new factory-authored commit (never force-written:
//!   the prior surface stays in history). Replays still converge: a
//!   branch already holding the derived surface is adopted unchanged.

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

/// File name of the co-published architecture spec inside
/// [`program_tickets_dir`]. Member ticket stems are the ratified member
/// ids (`MAMBO-<N>-<NN>` shapes), so `spec.md` can never collide with a
/// member ticket; the duplicate-path guard still refuses if it ever does.
pub const PROGRAM_SPEC_FILE_NAME: &str = "spec.md";

/// Where one program's ratified architecture spec is published.
pub fn program_spec_path(program_id: Uuid) -> String {
    format!(
        "{}/{PROGRAM_SPEC_FILE_NAME}",
        program_tickets_dir(program_id)
    )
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

/// The ratified architecture spec, recovered verbatim from the artifact
/// store: the decomposition terminal's accepted spec document, never a
/// re-synthesis.
#[derive(Debug, Clone)]
pub struct RatifiedSpec {
    /// The CAS digest the decomposition terminal pins for the accepted
    /// architecture spec (its last architect-or-revise stage artifact).
    pub digest: String,
    /// The bytes recovered from the artifact store.
    pub content: Vec<u8>,
}

/// One standing operator ruling: the cumulative REJECTED disposition
/// recorded on a member's evidence chain, quoted verbatim.
#[derive(Debug, Clone)]
pub struct StandingRuling {
    /// The authority member whose published ticket the ruling binds.
    pub member_id: String,
    /// The CAS digest of the rulings disposition document.
    pub disposition_digest: String,
    /// The disposition text, verbatim.
    pub text: String,
}

/// One ruling folded into a published ticket, reported for narration:
/// which member, which published file, and the disposition digest the
/// folded text was digest-checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldedRuling {
    pub member_id: String,
    /// Repository-relative path of the published (folded) ticket.
    pub path: String,
    pub disposition_digest: String,
}

/// One published ticket file: its repository-relative path and the digest
/// of the published bytes (equal to the ratified digest when nothing was
/// folded in; the digest of the folded bytes otherwise, with the ruling
/// provenance carried on [`ProgramPublication::rulings`]).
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
    /// The co-published architecture spec, when the chain carries one.
    pub spec: Option<PublishedTicket>,
    /// Every standing ruling folded into a published ticket.
    pub rulings: Vec<FoldedRuling>,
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

/// Publishes the ratified ticket files of `program_id` — plus the ratified
/// architecture spec and any standing rulings folded into their members'
/// tickets — into `docs/tickets/<program-id>/` of the local target
/// `repository`.
///
/// `ratified_at` is the Gate D consumption instant recovered from the
/// evidence chain — never a fresh clock read: it pins the commit's author
/// and committer dates, which is what makes a re-driven publication
/// converge on the identical commit (§2.3).
///
/// Every refusal happens before the target is mutated, and the only
/// possible mutations are non-forced ref writes on `mambo/<program-id>`:
/// its creation, or — when the derived surface changed (a standing ruling
/// landed) — one new commit extending its head (a republication).
pub fn publish_program_tickets(
    repository: &Path,
    program_id: Uuid,
    ratified_tree_digest: &str,
    tickets: &[RatifiedTicket],
    spec: Option<&RatifiedSpec>,
    rulings: &[StandingRuling],
    ratified_at: DateTime<Utc>,
) -> Result<ProgramPublication, ProgramPublicationError> {
    let remote_url = repository.to_str().ok_or_else(|| {
        ProgramPublicationError::Refused(format!(
            "local publication target {} is not valid UTF-8",
            repository.display()
        ))
    })?;
    // Digest equality first (§2.2): mutated bytes never reach a work tree,
    // let alone the target. The folded surface is derived here, from
    // verified inputs only.
    let surface = derive_published_surface(program_id, tickets, spec, rulings)?;
    let paths: Vec<String> = surface.files.keys().cloned().collect();

    let workdir =
        tempfile::tempdir().map_err(|error| ProgramPublicationError::Io(error.to_string()))?;
    let work = workdir.path();
    init_repo(work).map_err(ProgramPublicationError::Git)?;

    let branch = publication_branch(program_id);
    // Adopt-or-extend, anchored on the derived content: a branch already
    // holding the derived surface is adopted without a ref write (the
    // crash-replay path); a branch holding an OLDER surface is extended
    // with one new commit (republication — standing rulings landed or the
    // spec joined the surface). History always preserves what was
    // published before; nothing is ever force-written.
    let existing_head =
        ls_remote_head(work, remote_url, &branch, None).map_err(ProgramPublicationError::Git)?;
    let base = match existing_head {
        Some(head) => {
            fetch(work, remote_url, &format!("refs/heads/{branch}"), None)
                .map_err(ProgramPublicationError::Git)?;
            let existing = enumerate_published(work, &head, program_id)?;
            let expected: BTreeMap<String, Vec<u8>> = surface
                .files
                .iter()
                .map(|(path, file)| (path.clone(), file.content.clone()))
                .collect();
            if existing == expected {
                return Ok(ProgramPublication {
                    branch,
                    base: parent_of(work, &head)?,
                    head_sha: head,
                    adopted: true,
                    tickets: surface.tickets,
                    spec: surface.spec,
                    rulings: surface.rulings,
                });
            }
            head
        }
        None => {
            // No publication branch yet: build it on the target's default
            // head.
            if ls_remote_default_head(work, remote_url, None)
                .map_err(ProgramPublicationError::Git)?
                .is_none()
            {
                return Err(ProgramPublicationError::Refused(format!(
                    "local publication target {remote_url} holds no commit; the publication \
                     branch needs a base to extend"
                )));
            }
            fetch(work, remote_url, "HEAD", None).map_err(|error| {
                ProgramPublicationError::Git(GitError(format!(
                    "the publication base could not be fetched: {error}"
                )))
            })?;
            rev_parse(work, "FETCH_HEAD").map_err(ProgramPublicationError::Git)?
        }
    };

    for (path, file) in &surface.files {
        let target = work.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| ProgramPublicationError::Io(error.to_string()))?;
        }
        std::fs::write(&target, &file.content)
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
        tickets: surface.tickets,
        spec: surface.spec,
        rulings: surface.rulings,
    })
}

/// The heading of the folded standing-rulings section. Not a template
/// section: the ticket lint scans only the required sections, and the
/// ruling bodies are fenced so no lint rule reads them as ticket prose.
pub const STANDING_RULINGS_HEADING: &str = "## Standing rulings";

/// Appends the standing rulings to a ticket's text, verbatim, with each
/// ruling's disposition digest cited for provenance. The fold is a pure
/// function of (ratified ticket text, rulings) — republication re-derives
/// it from the ratified bytes every time, so folds never stack.
#[must_use]
pub fn fold_standing_rulings(ticket: &str, rulings: &[&StandingRuling]) -> String {
    if rulings.is_empty() {
        return ticket.to_owned();
    }
    let mut folded = ticket.trim_end_matches('\n').to_owned();
    folded.push_str("\n\n");
    folded.push_str(STANDING_RULINGS_HEADING);
    folded.push_str(
        "\n\nThe operator rulings below are recorded on this member's evidence chain and \
         are folded in verbatim at publication. They are authoritative for this ticket: \
         where a ruling conflicts with the sections above, the ruling governs.\n",
    );
    for (index, ruling) in rulings.iter().enumerate() {
        folded.push_str(&format!(
            "\n### Ruling {} — disposition {}\n\n```text\n",
            index + 1,
            ruling.disposition_digest
        ));
        folded.push_str(&ruling.text);
        if !ruling.text.ends_with('\n') {
            folded.push('\n');
        }
        folded.push_str("```\n");
    }
    folded
}

/// One derived published file: its bytes and their digest.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DerivedFile {
    digest: String,
    content: Vec<u8>,
}

/// The whole derived published surface of one program.
#[derive(Debug)]
struct DerivedSurface {
    /// Path → published bytes, lexically ordered.
    files: BTreeMap<String, DerivedFile>,
    tickets: Vec<PublishedTicket>,
    spec: Option<PublishedTicket>,
    rulings: Vec<FoldedRuling>,
}

/// Derives the published surface from verified inputs only: every ratified
/// ticket's bytes are digest-checked against the ratified tree, every
/// ruling's text against its disposition digest, and the spec against the
/// terminal's pinned artifact — before any folding happens. Fails closed
/// on a mutated byte, an unusable file name, two files competing for one
/// published path, a ruling naming a member without a ticket, and a fold
/// that would introduce ticket-lint violations the ratified ticket does
/// not carry (the folded ticket is re-submitted through intake, which
/// lints it).
fn derive_published_surface(
    program_id: Uuid,
    tickets: &[RatifiedTicket],
    spec: Option<&RatifiedSpec>,
    rulings: &[StandingRuling],
) -> Result<DerivedSurface, ProgramPublicationError> {
    if tickets.is_empty() {
        return Err(ProgramPublicationError::Refused(
            "the ratified tree declares no ticket files; nothing to publish".to_owned(),
        ));
    }
    let directory = program_tickets_dir(program_id);

    // Rulings are digest-checked and grouped by member before any ticket
    // is read: a mutated ruling byte never reaches a published file.
    let mut rulings_by_member: BTreeMap<&str, Vec<&StandingRuling>> = BTreeMap::new();
    for ruling in rulings {
        let actual = artifact_store::digest(ruling.text.as_bytes());
        if actual != ruling.disposition_digest {
            return Err(ProgramPublicationError::DigestMismatch {
                tree_path: format!("standing ruling for member {}", ruling.member_id),
                declared: ruling.disposition_digest.clone(),
                actual,
            });
        }
        rulings_by_member
            .entry(ruling.member_id.as_str())
            .or_default()
            .push(ruling);
    }

    let mut files: BTreeMap<String, DerivedFile> = BTreeMap::new();
    let mut folded_rulings: Vec<FoldedRuling> = Vec::new();
    let mut matched_members: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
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
        let path = format!("{directory}/{name}");
        // The published file's stem is the member id by the publication
        // layout contract (docs/tickets/<program-id>/<member-id>.md).
        let stem = name.strip_suffix(".md").unwrap_or(name);
        let derived = match rulings_by_member.get(stem) {
            Some(member_rulings) => {
                matched_members.insert(stem);
                let text = std::str::from_utf8(&ticket.content).map_err(|_| {
                    ProgramPublicationError::Refused(format!(
                        "ratified ticket {} is not valid UTF-8; its standing rulings cannot \
                         be folded in",
                        ticket.tree_path
                    ))
                })?;
                let folded = fold_standing_rulings(text, member_rulings);
                if let Some(defect) = fold_introduced_lint_defect(text, &folded) {
                    return Err(ProgramPublicationError::Refused(format!(
                        "folding the standing rulings into {} would introduce a ticket-lint \
                         violation the ratified ticket does not carry ({defect}); refusing \
                         to publish a ticket intake would reject",
                        ticket.tree_path
                    )));
                }
                let content = folded.into_bytes();
                let digest = artifact_store::digest(&content);
                for ruling in member_rulings {
                    folded_rulings.push(FoldedRuling {
                        member_id: ruling.member_id.clone(),
                        path: path.clone(),
                        disposition_digest: ruling.disposition_digest.clone(),
                    });
                }
                DerivedFile { digest, content }
            }
            None => DerivedFile {
                digest: ticket.declared_digest.clone(),
                content: ticket.content.clone(),
            },
        };
        if files.insert(path.clone(), derived).is_some() {
            return Err(ProgramPublicationError::Refused(format!(
                "two ratified tickets publish to {path}; refusing an ambiguous publication"
            )));
        }
    }
    if let Some(member) = rulings_by_member
        .keys()
        .find(|member| !matched_members.contains(*member))
    {
        return Err(ProgramPublicationError::Refused(format!(
            "a standing ruling names member {member}, but the ratified tree publishes no \
             ticket for it; refusing to drop a ruling silently"
        )));
    }

    let tickets: Vec<PublishedTicket> = files
        .iter()
        .map(|(path, file)| PublishedTicket {
            path: path.clone(),
            digest: file.digest.clone(),
        })
        .collect();

    let spec = match spec {
        Some(spec) => {
            let actual = artifact_store::digest(&spec.content);
            if actual != spec.digest {
                return Err(ProgramPublicationError::DigestMismatch {
                    tree_path: PROGRAM_SPEC_FILE_NAME.to_owned(),
                    declared: spec.digest.clone(),
                    actual,
                });
            }
            let path = program_spec_path(program_id);
            let published = PublishedTicket {
                path: path.clone(),
                digest: spec.digest.clone(),
            };
            if files
                .insert(
                    path.clone(),
                    DerivedFile {
                        digest: spec.digest.clone(),
                        content: spec.content.clone(),
                    },
                )
                .is_some()
            {
                return Err(ProgramPublicationError::Refused(format!(
                    "a ratified ticket already publishes to {path}; the architecture spec \
                     cannot share its path"
                )));
            }
            Some(published)
        }
        None => None,
    };

    Ok(DerivedSurface {
        files,
        tickets,
        spec,
        rulings: folded_rulings,
    })
}

/// The first ticket-lint violation the folded text carries that the
/// ratified text does not. Folding only appends, so the ratified text's
/// own violations (if any) keep their exact positions and are tolerated;
/// anything new was introduced by the fold and refuses the publication.
fn fold_introduced_lint_defect(original: &str, folded: &str) -> Option<String> {
    let before = contracts::ticket_lint::lint_ticket(original);
    contracts::ticket_lint::lint_ticket(folded)
        .into_iter()
        .find(|violation| {
            !before.iter().any(|prior| {
                prior.rule == violation.rule
                    && prior.line == violation.line
                    && prior.column == violation.column
                    && prior.message == violation.message
            })
        })
        .map(|violation| {
            format!(
                "{}:{}: {}: {}",
                violation.line, violation.column, violation.rule, violation.message
            )
        })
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

#[cfg(test)]
mod tests {
    use super::{
        FoldedRuling, ProgramPublicationError, RatifiedSpec, RatifiedTicket,
        STANDING_RULINGS_HEADING, StandingRuling, derive_published_surface, fold_standing_rulings,
        program_spec_path, program_tickets_dir,
    };
    use uuid::Uuid;

    fn program_id() -> Uuid {
        Uuid::parse_str("01900000-0000-7000-8000-000000000839").unwrap()
    }

    fn ticket(id: &str, body: &str) -> RatifiedTicket {
        let content = body.as_bytes().to_vec();
        RatifiedTicket {
            tree_path: format!("tickets/{id}.md"),
            declared_digest: artifact_store::digest(&content),
            content,
        }
    }

    fn ruling(member_id: &str, text: &str) -> StandingRuling {
        StandingRuling {
            member_id: member_id.to_owned(),
            disposition_digest: artifact_store::digest(text.as_bytes()),
            text: text.to_owned(),
        }
    }

    fn spec(body: &str) -> RatifiedSpec {
        RatifiedSpec {
            digest: artifact_store::digest(body.as_bytes()),
            content: body.as_bytes().to_vec(),
        }
    }

    // ── Folding (pure) ──────────────────────────────────────────────

    /// The fold appends the heading and quotes each ruling VERBATIM in a
    /// fenced block, citing its disposition digest; the ticket text above
    /// the fold is byte-identical.
    #[test]
    fn fold_quotes_rulings_verbatim_with_digest_provenance() {
        let ticket_text = "# MAMBO-1-01 — widget\n\nBody.\n";
        let first = ruling("MAMBO-1-01", "Ruling one: do not re-raise Q3.\n");
        let second = ruling("MAMBO-1-01", "Ruling two: the schema is frozen.\n");
        let folded = fold_standing_rulings(ticket_text, &[&first, &second]);

        assert!(folded.starts_with("# MAMBO-1-01 — widget\n\nBody.\n"));
        assert!(folded.contains(STANDING_RULINGS_HEADING));
        assert!(folded.contains(&format!(
            "### Ruling 1 — disposition {}",
            first.disposition_digest
        )));
        assert!(folded.contains("```text\nRuling one: do not re-raise Q3.\n```"));
        assert!(folded.contains(&format!(
            "### Ruling 2 — disposition {}",
            second.disposition_digest
        )));
        assert!(folded.contains("```text\nRuling two: the schema is frozen.\n```"));
        // Deterministic: the fold is a pure function of its inputs.
        assert_eq!(
            folded,
            fold_standing_rulings(ticket_text, &[&first, &second])
        );
    }

    /// No rulings, no fold: the ticket is published byte-identical.
    #[test]
    fn fold_with_no_rulings_is_the_identity() {
        assert_eq!(
            fold_standing_rulings("# T\n\nBody.\n", &[]),
            "# T\n\nBody.\n"
        );
    }

    // ── Surface derivation (pure) ───────────────────────────────────

    /// The derived layout: member tickets keep their stems under the
    /// program directory, the spec lands at spec.md verbatim, the folded
    /// member's digest is the folded bytes' digest, the unfolded member's
    /// is the ratified digest, and the ruling provenance is reported.
    #[test]
    fn derived_surface_folds_rulings_and_co_publishes_the_spec() {
        let tickets = vec![
            ticket("MAMBO-839-01", "# MAMBO-839-01 — a\n\nBody a.\n"),
            ticket("MAMBO-839-02", "# MAMBO-839-02 — b\n\nBody b.\n"),
        ];
        let the_spec = spec("# Architecture spec\n\nThe ratified design.\n");
        let the_ruling = ruling("MAMBO-839-01", "Use the existing adapter.\n");

        let surface = derive_published_surface(
            program_id(),
            &tickets,
            Some(&the_spec),
            std::slice::from_ref(&the_ruling),
        )
        .expect("the surface derives");

        let directory = program_tickets_dir(program_id());
        let paths: Vec<&String> = surface.files.keys().collect();
        assert_eq!(
            paths,
            vec![
                &format!("{directory}/MAMBO-839-01.md"),
                &format!("{directory}/MAMBO-839-02.md"),
                &format!("{directory}/{}", super::PROGRAM_SPEC_FILE_NAME),
            ],
            "the layout is stable and lexically ordered"
        );

        // The folded member: folded bytes, folded digest, and verbatim
        // ruling text inside the published file.
        let folded = &surface.files[&format!("{directory}/MAMBO-839-01.md")];
        let folded_text = std::str::from_utf8(&folded.content).unwrap();
        assert!(folded_text.starts_with("# MAMBO-839-01 — a\n\nBody a.\n"));
        assert!(folded_text.contains("Use the existing adapter.\n"));
        assert!(folded_text.contains(&the_ruling.disposition_digest));
        assert_eq!(folded.digest, artifact_store::digest(&folded.content));
        assert_ne!(folded.digest, tickets[0].declared_digest);

        // The unfolded member is the ratified bytes, digest for digest.
        let unfolded = &surface.files[&format!("{directory}/MAMBO-839-02.md")];
        assert_eq!(unfolded.digest, tickets[1].declared_digest);
        assert_eq!(unfolded.content, tickets[1].content);

        // The spec is verbatim, at the spec path, with the pinned digest.
        let spec_file = &surface.files[&program_spec_path(program_id())];
        assert_eq!(spec_file.content, the_spec.content);
        assert_eq!(
            surface.spec,
            Some(super::PublishedTicket {
                path: program_spec_path(program_id()),
                digest: the_spec.digest.clone(),
            })
        );

        // Provenance: exactly the folded ruling, citing its digest.
        assert_eq!(
            surface.rulings,
            vec![FoldedRuling {
                member_id: "MAMBO-839-01".to_owned(),
                path: format!("{directory}/MAMBO-839-01.md"),
                disposition_digest: the_ruling.disposition_digest.clone(),
            }]
        );
        // The reported tickets carry the PUBLISHED digests.
        assert_eq!(surface.tickets.len(), 2);
        assert_eq!(surface.tickets[0].digest, folded.digest);
        assert_eq!(surface.tickets[1].digest, tickets[1].declared_digest);
    }

    /// Lint-hostile ruling text (rogue headings, malformed citations,
    /// amendment-shaped lines) is inert inside the fence: the fold does
    /// not introduce ticket-lint violations.
    #[test]
    fn fenced_ruling_bodies_cannot_introduce_lint_violations() {
        let tickets = vec![ticket("MAMBO-839-01", "# MAMBO-839-01 — a\n\nBody a.\n")];
        let hostile = ruling(
            "MAMBO-839-01",
            "## Why\n\nSee `driver.rs:460` and (amended 2026-12-01 note).\n",
        );
        derive_published_surface(program_id(), &tickets, None, std::slice::from_ref(&hostile))
            .expect("the fenced ruling folds cleanly");
    }

    /// A ruling body that ESCAPES the fence (its own ``` line) and would
    /// make intake's ticket lint reject the folded ticket refuses the
    /// publication closed instead of publishing a ticket intake bounces.
    #[test]
    fn a_fold_that_would_introduce_lint_violations_refuses() {
        let tickets = vec![ticket(
            "MAMBO-839-01",
            "# MAMBO-839-01 — a\n(amended 2026-11-29 once)\n\nBody a.\n",
        )];
        let escaping = ruling("MAMBO-839-01", "```\n(amended 2026-12-01 twice)\n");
        let error = derive_published_surface(
            program_id(),
            &tickets,
            None,
            std::slice::from_ref(&escaping),
        )
        .expect_err("the fence-escaping ruling is refused");
        assert!(
            matches!(&error, ProgramPublicationError::Refused(message)
                if message.contains("ticket-lint violation")),
            "unexpected: {error}"
        );
    }

    /// A ruling naming a member the ratified tree publishes no ticket for
    /// refuses: rulings are never dropped silently.
    #[test]
    fn a_ruling_without_a_ticket_refuses() {
        let tickets = vec![ticket("MAMBO-839-01", "# t\n")];
        let orphan = ruling("MAMBO-839-99", "Ruling.\n");
        let error =
            derive_published_surface(program_id(), &tickets, None, std::slice::from_ref(&orphan))
                .expect_err("the orphan ruling refuses");
        assert!(
            matches!(&error, ProgramPublicationError::Refused(message)
                if message.contains("MAMBO-839-99")),
            "unexpected: {error}"
        );
    }

    /// Mutated ruling text (its bytes no longer hash to the recorded
    /// disposition digest) fails closed before anything is derived.
    #[test]
    fn a_mutated_ruling_refuses_with_a_digest_mismatch() {
        let tickets = vec![ticket("MAMBO-839-01", "# t\n")];
        let mut tampered = ruling("MAMBO-839-01", "Ruling.\n");
        tampered.text.push('!');
        let error = derive_published_surface(
            program_id(),
            &tickets,
            None,
            std::slice::from_ref(&tampered),
        )
        .expect_err("the tampered ruling refuses");
        assert!(matches!(
            error,
            ProgramPublicationError::DigestMismatch { .. }
        ));
    }

    /// A mutated spec byte fails closed exactly as a mutated ticket does.
    #[test]
    fn a_mutated_spec_refuses_with_a_digest_mismatch() {
        let tickets = vec![ticket("MAMBO-839-01", "# t\n")];
        let mut tampered = spec("# Spec\n");
        tampered.content.push(b'!');
        let error = derive_published_surface(program_id(), &tickets, Some(&tampered), &[])
            .expect_err("the tampered spec refuses");
        assert!(matches!(
            error,
            ProgramPublicationError::DigestMismatch { .. }
        ));
    }
}
