//! Publication of one completed execution request (SALSA-2-13, extended
//! by SALSA-3-08): verify the durable execution facts, assemble the
//! result-tree commit on the pinned base, and push `salsa/<request-id>`
//! to the selected target. The local target (ADR-0010's golden path)
//! pushes to an operator-configured local Git repository with zero
//! GitHub credentials and zero GitHub API calls; the GitHub target
//! additionally opens (or adopts) the draft pull request, posts (or
//! adopts) the single evidence comment, and always finalizes the
//! credential. Both targets record the durable publication facts.
//!
//! Admission is fail-closed and happens before any credential is minted
//! or any remote mutation is attempted. Idempotency is content-anchored:
//! adoption equality is the canonical tree-content digest — never raw
//! archive bytes and never commit SHAs. Publication appends NOTHING to
//! the evidence chain (ticket N9.1).

use std::collections::BTreeMap;
use std::path::Path;

use artifact_store::ArtifactStore;
use chrono::Utc;
use contracts::{
    EVIDENCE_SCHEMA_VERSION_V2, EvidenceEnvelopeV2, EvidenceRequestTypeV1, OutcomeStatus,
    StageNameV1, StageVerdict,
};
use identity::{Action, IdentityPolicy};
use orchestration::execution::admission::parse_sole_target;
use orchestration::execution::machine::{ORCHESTRATION_PRINCIPAL, RESULT_TREE_CLAIM_KEY};
use orchestration::execution::persistence::ExecutionStateRepo;
use sqlx::PgPool;
use uuid::Uuid;

use crate::admission;
use crate::api::{GitHubApi, GitHubError, PullRequestFacts, SecretToken};
use crate::archive::{ValidatedTree, canonical_tree_digest, materialize, validate_archive};
use crate::config::GitHubAppConfig;
use crate::credentials::{MintError, RevocationOutcome, finalize_credential, mint_credential};
use crate::gitwork::{
    GitError, commit_worktree, fetch, init_repo, ls_remote_head, push_commit, remote_tree_files,
};
use crate::persistence::{
    CredentialLedger, GhStoreError, PublicationLedger, PublicationRecord, PublicationTarget,
};
use crate::scan;

/// The ticket-mandated measure key carrying the admitted ticket digest in
/// terminal execution evidence.
const TICKET_DIGEST_MEASURE_PREFIX: &str = "admission.ticket_digest=";

/// The stable, machine-findable marker identifying the single evidence
/// comment of a publication.
pub fn publication_marker(request_id: Uuid) -> String {
    format!("<!-- salsa-publication:{request_id} -->")
}

/// The deterministic publication branch of a request.
pub fn publication_branch(request_id: Uuid) -> String {
    format!("salsa/{request_id}")
}

/// Commit identity of local-target publications (SALSA-3-08): the local
/// golden path requires no GitHub App configuration, so authorship is a
/// fixed factory identity. Provenance is anchored by the result-tree
/// digest in the commit message, never by authorship.
pub const LOCAL_BOT_NAME: &str = "salsa-factory";
/// See [`LOCAL_BOT_NAME`].
pub const LOCAL_BOT_EMAIL: &str = "salsa-factory@localhost";

/// Where to publish. The `Local` variant structurally carries no GitHub
/// API handle, App configuration, or credential inputs: the golden path
/// (ADR-0010) cannot mint, revoke, or call GitHub by construction.
pub enum PublishTarget<'a> {
    /// An operator-configured local Git repository (bare or a working
    /// clone), addressed as a path remote and mutated only by the
    /// creation of the publication ref.
    Local { repository: &'a Path },
    /// The configured GitHub repository, with the full draft-PR and
    /// evidence-comment workflow under a short-lived minted credential.
    GitHub {
        config: &'a GitHubAppConfig,
        api: &'a dyn GitHubApi,
        /// The authenticated git remote (https in production; tests
        /// inject local bare repositories).
        remote_url: &'a str,
    },
}

/// Everything `publish` needs. The caller (CLI) has already verified the
/// evidence hash chain; `evidence` carries the request's envelope bytes in
/// chain order.
pub struct PublishContext<'a> {
    pub request_id: Uuid,
    pub target: PublishTarget<'a>,
    pub policy: &'a IdentityPolicy,
    pub pool: PgPool,
    pub evidence: &'a [Vec<u8>],
    /// Pinned secret/dependency scanner configuration for the admission
    /// guards (SALSA-3-02). Always required: publication without working
    /// scanners refuses fail-closed.
    pub scanners: &'a scan::ScannerConfig,
}

/// The durable outcome of a successful publication.
#[derive(Debug)]
pub struct PublicationFacts {
    pub record: PublicationRecord,
    /// True when an identical prior publication was adopted instead of
    /// re-executed.
    pub reused: bool,
    /// The rendered evidence envelope of a fresh local publication, for
    /// the CLI to deliver to the operator. `None` for GitHub targets
    /// (the envelope lands as the PR comment) and for durable replays
    /// (the body is re-derivable from the same durable inputs).
    pub envelope_markdown: Option<String>,
}

/// Every way publication refuses or fails. Variants carry no token
/// material: GitHub and git errors are redacted at their boundaries.
#[derive(Debug)]
pub enum PublishError {
    /// The publishing principal lacks `open-pr`. Nothing was read or
    /// written.
    Authorization(String),
    /// A fail-closed admission check refused before any side effect.
    Admission(String),
    /// Prior remote or durable state disagrees with this request's
    /// verified content; never overwritten, never deleted.
    Conflict(String),
    GitHub(GitHubError),
    Git(GitError),
    Store(GhStoreError),
    Mint(MintError),
    /// Publication work finished (or failed) but the credential could not
    /// be revoked: a security event. The typed exception is already on
    /// the audit row; the command must exit non-success even when `facts`
    /// are present (ticket N10).
    RevocationFailure {
        mint_id: Uuid,
        exception: String,
        facts: Option<Box<PublicationFacts>>,
        /// The publication error this revocation failure eclipsed, if the
        /// publication itself also failed.
        publication_error: Option<Box<PublishError>>,
    },
    Io(String),
}

impl std::fmt::Display for PublishError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Authorization(detail) => write!(formatter, "authorization refused: {detail}"),
            Self::Admission(detail) => write!(formatter, "publication admission refused: {detail}"),
            Self::Conflict(detail) => write!(formatter, "publication conflict: {detail}"),
            Self::GitHub(error) => write!(formatter, "{error}"),
            Self::Git(error) => write!(formatter, "{error}"),
            Self::Store(error) => write!(formatter, "{error}"),
            Self::Mint(error) => write!(formatter, "{error}"),
            Self::RevocationFailure {
                mint_id,
                exception,
                facts,
                publication_error,
            } => {
                write!(
                    formatter,
                    "SECURITY EVENT: credential revocation failed for mint {mint_id}: {exception}"
                )?;
                if facts.is_some() {
                    write!(formatter, " (publication itself completed)")?;
                }
                if let Some(error) = publication_error {
                    write!(formatter, "; publication also failed: {error}")?;
                }
                Ok(())
            }
            Self::Io(detail) => write!(formatter, "publication io failed: {detail}"),
        }
    }
}

impl std::error::Error for PublishError {}

/// Publishes one completed execution request. See the module docs for the
/// exact sequence; every step is fail-closed.
pub async fn publish(context: PublishContext<'_>) -> Result<PublicationFacts, PublishError> {
    // 1. Authorization precedes every side effect, read or write.
    context
        .policy
        .require(ORCHESTRATION_PRINCIPAL, Action::OpenPr)
        .map_err(|error| PublishError::Authorization(error.to_string()))?;

    let repo = ExecutionStateRepo::new(context.pool.clone());
    let store = ArtifactStore::new(context.pool.clone());
    let publications = PublicationLedger::new(context.pool.clone());
    let ledger = CredentialLedger::new(context.pool.clone());

    // 2. The request-scoped result-tree claim anchors everything.
    let claimed_digest = repo
        .claimed_digest(context.request_id, RESULT_TREE_CLAIM_KEY)
        .await
        .map_err(|error| PublishError::Admission(error.to_string()))?
        .ok_or_else(|| {
            PublishError::Admission(format!(
                "request {} has no {RESULT_TREE_CLAIM_KEY} claim; nothing to publish",
                context.request_id
            ))
        })?;

    // 3. Replay: durable facts return as-is for the same verified digest;
    //    a different digest is a conflict, never a second publication.
    if let Some(existing) = publications
        .get(context.request_id)
        .await
        .map_err(PublishError::Store)?
    {
        if existing.result_tree_digest == claimed_digest {
            return Ok(PublicationFacts {
                record: existing,
                reused: true,
                envelope_markdown: None,
            });
        }
        return Err(PublishError::Conflict(format!(
            "request {} is already published at {} but the execution claim is {}",
            context.request_id, existing.result_tree_digest, claimed_digest
        )));
    }

    // 4. Verifying CAS read of the result-tree archive.
    let archive_bytes = store
        .get(&claimed_digest)
        .await
        .map_err(|error| PublishError::Admission(format!("CAS read failed: {error}")))?
        .ok_or_else(|| {
            PublishError::Admission(format!(
                "claimed result tree {claimed_digest} is not resolvable in the CAS"
            ))
        })?
        .content;
    let recomputed = artifact_store::digest(&archive_bytes);
    if recomputed != claimed_digest {
        return Err(PublishError::Admission(format!(
            "CAS returned bytes digesting to {recomputed}, not the claimed {claimed_digest}"
        )));
    }

    // 5. Digest-anchored final-operation lookup (N9.4): unique, never
    //    "latest by recency".
    let final_operation = repo
        .completed_operation_for_output_digest(context.request_id, &claimed_digest)
        .await
        .map_err(|error| PublishError::Admission(error.to_string()))?;

    // 6. The terminal execute envelope must exist, be accepted, carry the
    //    claimed digest, and show a passing test stage.
    let envelope = terminal_execute_envelope(context.request_id, context.evidence)?;
    if envelope.outcome.status != OutcomeStatus::Accepted {
        return Err(PublishError::Admission(format!(
            "terminal envelope outcome is {:?}, not accepted",
            envelope.outcome.status.as_str()
        )));
    }
    let terminal_tree =
        consistency::execution::terminal_result_tree(&envelope).ok_or_else(|| {
            PublishError::Admission("terminal envelope records no result-tree measure".to_owned())
        })?;
    if terminal_tree != claimed_digest {
        return Err(PublishError::Admission(format!(
            "terminal envelope binds result tree {terminal_tree}, claim is {claimed_digest}"
        )));
    }
    let test_passed = envelope
        .stages
        .iter()
        .any(|stage| stage.name == StageNameV1::Test && stage.verdict == StageVerdict::Pass);
    if !test_passed {
        return Err(PublishError::Admission(
            "terminal envelope records no passing test stage".to_owned(),
        ));
    }

    // 7. The admitted ticket: exactly one ticket-digest measure, resolved
    //    through the CAS, title parsed from its boundary line.
    let ticket_digest = sole_ticket_digest(&envelope)?;
    let ticket_bytes = store
        .get(&ticket_digest)
        .await
        .map_err(|error| PublishError::Admission(format!("ticket CAS read failed: {error}")))?
        .ok_or_else(|| {
            PublishError::Admission(format!(
                "admitted ticket {ticket_digest} is not resolvable in the CAS"
            ))
        })?
        .content;
    let pr_title = ticket_title(&ticket_bytes)?;

    // 8. Pinned target: exactly one target binding supplies the pinned
    //    base. For GitHub it must also name the configured repository;
    //    for local targets containment is enforced by fetching the
    //    pinned base from the local repository itself (a target that
    //    does not contain it fails closed below).
    let target_refs = envelope.provenance.target_refs.clone().unwrap_or_default();
    let target = parse_sole_target(&target_refs)
        .map_err(|error| PublishError::Admission(format!("target binding: {error:?}")))?;
    if let PublishTarget::GitHub { config, .. } = &context.target
        && target.repository != config.repository
    {
        return Err(PublishError::Admission(format!(
            "execution target repository {:?} is not the configured publication repository {:?}",
            target.repository, config.repository
        )));
    }

    // 9. Strict archive validation and the canonical tree-content digest.
    let tree = validate_archive(&archive_bytes)
        .map_err(|error| PublishError::Admission(error.to_string()))?;
    let tree_digest = canonical_tree_digest(&tree.files);

    // 10. Approver enrichment for the evidence comment (approvals rows via
    //     consumption approval ids), read before any credential exists.
    let approvers = consumption_approvers(&context.pool, &envelope).await?;
    let comment_body = render_publication_comment(
        context.request_id,
        &claimed_digest,
        &envelope,
        &approvers,
        &final_operation.stage_name,
    );

    // 11. Target dispatch. Shared admission (steps 1–10) is complete;
    //     only target-specific side effects remain.
    let (config, api, remote_url) = match context.target {
        PublishTarget::Local { repository } => {
            // The golden path: push-only local publication. No
            // credential exists on this arm by construction.
            return publish_local(
                context.request_id,
                &publications,
                repository,
                &target.pinned_ref,
                &tree,
                &tree_digest,
                &claimed_digest,
                &comment_body,
                context.scanners,
            )
            .await;
        }
        PublishTarget::GitHub {
            config,
            api,
            remote_url,
        } => (config, api, remote_url),
    };

    // Credential window (GitHub only): mint (audit row persists first),
    // do all remote work, then always finalize.
    let minted = mint_credential(
        api,
        &ledger,
        context.request_id,
        config.installation_id,
        &config.repository,
    )
    .await
    .map_err(PublishError::Mint)?;

    let publication = publish_with_token(
        context.request_id,
        config,
        api,
        remote_url,
        context.scanners,
        &publications,
        &minted.token,
        &target.pinned_ref,
        &tree,
        &tree_digest,
        &claimed_digest,
        &pr_title,
        &comment_body,
    )
    .await;

    let revocation = finalize_credential(api, &ledger, minted.mint_id, &minted.token).await;

    match (publication, revocation) {
        (Ok(facts), Ok(RevocationOutcome::Revoked)) => Ok(facts),
        (publication, Ok(RevocationOutcome::Failed { mint_id, exception })) => {
            let (facts, publication_error) = match publication {
                Ok(facts) => (Some(Box::new(facts)), None),
                Err(error) => (None, Some(Box::new(error))),
            };
            Err(PublishError::RevocationFailure {
                mint_id,
                exception,
                facts,
                publication_error,
            })
        }
        (_, Err(store)) => Err(PublishError::Store(GhStoreError(format!(
            "revocation outcome row could not be recorded: {store}"
        )))),
        (Err(error), Ok(RevocationOutcome::Revoked)) => Err(error),
    }
}

/// The outcome of the target-agnostic branch phase.
#[derive(Debug)]
pub struct BranchOutcome {
    /// The head commit of `salsa/<request-id>` on the target.
    pub head_sha: String,
    /// False when an existing identical branch was adopted without any
    /// ref update.
    pub pushed: bool,
}

/// The shared, target-agnostic git phase (SALSA-3-08): fail-closed guard
/// evaluation over the pinned base, then content-anchored create-or-adopt
/// of the publication branch. Runs entirely in an isolated temporary
/// workspace; the target is touched only as a remote, and the only
/// possible mutation is the non-forced creation of `salsa/<request-id>`.
/// `token` is `None` for local path remotes.
#[allow(clippy::too_many_arguments)]
pub fn admit_and_push_branch(
    request_id: Uuid,
    remote_url: &str,
    token: Option<&SecretToken>,
    pinned_base: &str,
    tree: &ValidatedTree,
    tree_digest: &str,
    claimed_digest: &str,
    bot_name: &str,
    bot_email: &str,
    scanners: &scan::ScannerConfig,
) -> Result<BranchOutcome, PublishError> {
    let branch = publication_branch(request_id);
    let workdir = tempfile::tempdir().map_err(|error| PublishError::Io(error.to_string()))?;
    let work = workdir.path();
    init_repo(work).map_err(PublishError::Git)?;

    // The guard runs after a read-only fetch of the pinned base but before
    // materialization, commit creation, push, or any GitHub API operation.
    fetch(work, remote_url, pinned_base, token).map_err(|error| {
        PublishError::Admission(format!(
            "pinned base {pinned_base} could not be fetched for guard evaluation: {error}"
        ))
    })?;
    let base_files = remote_tree_files(work, pinned_base).map_err(|error| {
        PublishError::Admission(format!(
            "cannot enumerate pinned base for guard evaluation: {error}"
        ))
    })?;
    admission::evaluate(pinned_base, &base_files, tree).map_err(PublishError::Admission)?;
    // SALSA-3-02: the secret and dependency-advisory guards run at the
    // same fail-closed seam, still before materialization, commit, push,
    // or any GitHub API mutation.
    scan::evaluate(scanners, &base_files, tree).map_err(PublishError::Admission)?;

    // Branch create-or-adopt, anchored on canonical tree content.
    match ls_remote_head(work, remote_url, &branch, token).map_err(PublishError::Git)? {
        Some(remote_head) => {
            fetch(work, remote_url, &remote_head, token).map_err(PublishError::Git)?;
            let remote_files = remote_tree_files(work, &remote_head).map_err(|error| {
                PublishError::Conflict(format!(
                    "existing branch {branch} cannot be content-verified: {error}"
                ))
            })?;
            let remote_digest = canonical_tree_digest(&remote_files);
            if remote_digest != tree_digest {
                return Err(PublishError::Conflict(format!(
                    "branch {branch} exists with different content \
                     (remote tree {remote_digest}, verified tree {tree_digest}); refusing to touch it"
                )));
            }
            Ok(BranchOutcome {
                head_sha: remote_head,
                pushed: false,
            })
        }
        None => {
            fetch(work, remote_url, pinned_base, token).map_err(|error| {
                PublishError::Git(GitError(format!(
                    "pinned base {pinned_base} could not be fetched: {error}"
                )))
            })?;
            materialize(tree, work).map_err(|error| PublishError::Io(error.to_string()))?;
            let commit = commit_worktree(
                work,
                pinned_base,
                &tree.files,
                bot_name,
                bot_email,
                &format!("SALSA publication {request_id}\n\nresult-tree {claimed_digest}"),
            )
            .map_err(PublishError::Git)?;
            push_commit(work, remote_url, &commit, &branch, token).map_err(PublishError::Git)?;
            Ok(BranchOutcome {
                head_sha: commit,
                pushed: true,
            })
        }
    }
}

/// Local-target publication (ADR-0010's golden path): the shared branch
/// phase against the local path remote with no token, then the durable
/// record. No credential and no GitHub API exist on this path.
#[allow(clippy::too_many_arguments)]
async fn publish_local(
    request_id: Uuid,
    publications: &PublicationLedger,
    repository: &Path,
    pinned_base: &str,
    tree: &ValidatedTree,
    tree_digest: &str,
    claimed_digest: &str,
    envelope_markdown: &str,
    scanners: &scan::ScannerConfig,
) -> Result<PublicationFacts, PublishError> {
    let remote_url = repository.to_str().ok_or_else(|| {
        PublishError::Admission(format!(
            "local target path {} is not valid UTF-8",
            repository.display()
        ))
    })?;
    let outcome = admit_and_push_branch(
        request_id,
        remote_url,
        None,
        pinned_base,
        tree,
        tree_digest,
        claimed_digest,
        LOCAL_BOT_NAME,
        LOCAL_BOT_EMAIL,
        scanners,
    )?;
    let record = PublicationRecord {
        request_id,
        result_tree_digest: claimed_digest.to_owned(),
        branch: publication_branch(request_id),
        head_sha: outcome.head_sha,
        target: PublicationTarget::Local,
        pr_number: None,
        pr_url: None,
        comment_id: None,
        created_at: Utc::now(),
    };
    publications
        .insert(&record)
        .await
        .map_err(PublishError::Store)?;
    Ok(PublicationFacts {
        record,
        reused: false,
        envelope_markdown: Some(envelope_markdown.to_owned()),
    })
}

/// The remote-side work performed while the credential is live: branch
/// create-or-adopt, draft PR create-or-adopt, comment create-or-adopt,
/// then the durable publication record.
#[allow(clippy::too_many_arguments)]
async fn publish_with_token(
    request_id: Uuid,
    config: &GitHubAppConfig,
    api: &dyn GitHubApi,
    remote_url: &str,
    scanners: &scan::ScannerConfig,
    publications: &PublicationLedger,
    token: &SecretToken,
    pinned_base: &str,
    tree: &ValidatedTree,
    tree_digest: &str,
    claimed_digest: &str,
    pr_title: &str,
    comment_body: &str,
) -> Result<PublicationFacts, PublishError> {
    let branch = publication_branch(request_id);
    let head_sha = admit_and_push_branch(
        request_id,
        remote_url,
        Some(token),
        pinned_base,
        tree,
        tree_digest,
        claimed_digest,
        &config.bot_name,
        &config.bot_email,
        scanners,
    )?
    .head_sha;

    // Draft PR create-or-adopt.
    let pulls = api
        .pull_requests_for_head(token, &branch)
        .await
        .map_err(PublishError::GitHub)?;
    let matching: Vec<&PullRequestFacts> = pulls
        .iter()
        .filter(|pull| pull.head_ref == branch)
        .collect();
    let pull = match matching.len() {
        0 => {
            let base = api
                .default_branch(token)
                .await
                .map_err(PublishError::GitHub)?;
            let body = format!(
                "Automated SALSA publication.\n\n\
                 - Request: `{request_id}`\n- Result tree: `{claimed_digest}`\n"
            );
            api.create_draft_pull_request(token, pr_title, &body, &branch, &base)
                .await
                .map_err(PublishError::GitHub)?
        }
        1 => {
            let existing = matching[0];
            if existing.head_sha != head_sha {
                return Err(PublishError::Conflict(format!(
                    "pull request #{} for {branch} has head {} but the verified branch head is \
                     {head_sha}",
                    existing.number, existing.head_sha
                )));
            }
            existing.clone()
        }
        many => {
            return Err(PublishError::Conflict(format!(
                "{many} pull requests exist for head {branch}; publication requires exactly one"
            )));
        }
    };

    // Evidence comment create-or-adopt: exactly one marker comment,
    // authored by the configured bot, agreeing on the digest.
    let marker = publication_marker(request_id);
    let comments = api
        .issue_comments(token, pull.number)
        .await
        .map_err(PublishError::GitHub)?;
    let marked: Vec<_> = comments
        .iter()
        .filter(|comment| comment.body.contains(&marker))
        .collect();
    let comment_id = match marked.len() {
        0 => {
            api.create_issue_comment(token, pull.number, comment_body)
                .await
                .map_err(PublishError::GitHub)?
                .id
        }
        1 => {
            let existing = marked[0];
            if existing.author_login != config.bot_name {
                return Err(PublishError::Conflict(format!(
                    "publication comment on #{} is authored by {:?}, not the configured bot {:?}",
                    pull.number, existing.author_login, config.bot_name
                )));
            }
            if !existing.body.contains(claimed_digest) {
                return Err(PublishError::Conflict(format!(
                    "publication comment on #{} does not carry the verified result tree \
                     {claimed_digest}",
                    pull.number
                )));
            }
            existing.id
        }
        many => {
            return Err(PublishError::Conflict(format!(
                "{many} publication-marker comments exist on #{}; exactly one is valid",
                pull.number
            )));
        }
    };

    // Durable facts only after branch, PR, and comment all exist.
    let record = PublicationRecord {
        request_id,
        result_tree_digest: claimed_digest.to_owned(),
        branch,
        head_sha,
        target: PublicationTarget::Github,
        pr_number: Some(pull.number as i64),
        pr_url: Some(pull.html_url.clone()),
        comment_id: Some(comment_id as i64),
        created_at: Utc::now(),
    };
    publications
        .insert(&record)
        .await
        .map_err(PublishError::Store)?;
    Ok(PublicationFacts {
        record,
        reused: false,
        envelope_markdown: None,
    })
}

/// The terminal (latest) declared-v2 execute envelope of the request.
/// Shape inference never happens: records that do not declare v2 are
/// skipped; the newest declared execute envelope is terminal.
fn terminal_execute_envelope(
    request_id: Uuid,
    evidence: &[Vec<u8>],
) -> Result<EvidenceEnvelopeV2, PublishError> {
    let mut terminal: Option<EvidenceEnvelopeV2> = None;
    for bytes in evidence {
        let Ok(envelope) = serde_json::from_slice::<EvidenceEnvelopeV2>(bytes) else {
            continue;
        };
        if envelope.schema_version == EVIDENCE_SCHEMA_VERSION_V2
            && envelope.request_type == EvidenceRequestTypeV1::Execute
            && envelope.request_id == request_id
        {
            terminal = Some(envelope);
        }
    }
    terminal.ok_or_else(|| {
        PublishError::Admission(format!(
            "request {request_id} has no declared-v2 terminal execute envelope"
        ))
    })
}

/// Exactly one `admission.ticket_digest=` measure must exist.
fn sole_ticket_digest(envelope: &EvidenceEnvelopeV2) -> Result<String, PublishError> {
    let digests: Vec<&str> = envelope
        .outcome
        .measures
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter_map(|measure| measure.strip_prefix(TICKET_DIGEST_MEASURE_PREFIX))
        .collect();
    match digests.as_slice() {
        [single] if !single.is_empty() => Ok((*single).to_owned()),
        [] => Err(PublishError::Admission(
            "terminal envelope records no admission.ticket_digest measure".to_owned(),
        )),
        many => Err(PublishError::Admission(format!(
            "terminal envelope records {} admission.ticket_digest measures; exactly one is valid",
            many.len()
        ))),
    }
}

/// Parses the PR title from the admitted ticket's boundary line, mirroring
/// the N7a member grammar: the first line is exactly `# <ID>: <title>`.
pub fn ticket_title(ticket_bytes: &[u8]) -> Result<String, PublishError> {
    let text = std::str::from_utf8(ticket_bytes)
        .map_err(|_| PublishError::Admission("admitted ticket is not UTF-8".to_owned()))?;
    let first_line = text.lines().next().unwrap_or_default();
    let rest = first_line.strip_prefix("# ").ok_or_else(|| {
        PublishError::Admission(format!(
            "admitted ticket does not begin with a `# <ID>: <title>` boundary line: {first_line:?}"
        ))
    })?;
    let (id, title) = rest.split_once(": ").ok_or_else(|| {
        PublishError::Admission(format!(
            "admitted ticket boundary line lacks `: ` after the id: {first_line:?}"
        ))
    })?;
    if id.is_empty() || id.contains(char::is_whitespace) || title.trim().is_empty() {
        return Err(PublishError::Admission(format!(
            "admitted ticket boundary line is malformed: {first_line:?}"
        )));
    }
    Ok(format!("{id}: {}", title.trim()))
}

/// Resolves the approver of every consumption via the approvals store.
async fn consumption_approvers(
    pool: &PgPool,
    envelope: &EvidenceEnvelopeV2,
) -> Result<BTreeMap<Uuid, String>, PublishError> {
    let approvals = approvals::Approvals::new(pool.clone());
    let mut approvers = BTreeMap::new();
    for consumption in envelope.consumptions.as_deref().unwrap_or_default() {
        let row = approvals
            .get(&consumption.approval_id.to_string())
            .await
            .map_err(|error| PublishError::Admission(format!("approvals read failed: {error}")))?
            .ok_or_else(|| {
                PublishError::Admission(format!(
                    "consumption references unknown approval {}",
                    consumption.approval_id
                ))
            })?;
        approvers.insert(consumption.approval_id, row.approver);
    }
    Ok(approvers)
}

/// Renders the single deterministic evidence comment: marker, stage
/// records, approval facts, the result-tree digest, and the exact local
/// verification commands.
pub fn render_publication_comment(
    request_id: Uuid,
    result_tree_digest: &str,
    envelope: &EvidenceEnvelopeV2,
    approvers: &BTreeMap<Uuid, String>,
    final_stage: &str,
) -> String {
    let mut body = String::new();
    body.push_str(&publication_marker(request_id));
    body.push_str("\n## SALSA publication evidence\n\n");
    body.push_str(&format!("- Request: `{request_id}`\n"));
    body.push_str(&format!("- Result tree: `{result_tree_digest}`\n"));
    body.push_str(&format!("- Final operation stage: `{final_stage}`\n\n"));

    body.push_str(
        "### Stages\n\n| stage | accountable actor | verdict | artifacts |\n|---|---|---|---|\n",
    );
    for stage in &envelope.stages {
        let actor = stage
            .actor
            .as_ref()
            .map(|actor| actor.accountable.clone())
            .unwrap_or_else(|| "(deterministic)".to_owned());
        let artifacts = stage
            .artifacts
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|digest| format!("`{digest}`"))
            .collect::<Vec<_>>()
            .join("<br>");
        body.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            stage.name.as_str(),
            actor,
            stage.verdict.as_str(),
            if artifacts.is_empty() {
                "—".to_owned()
            } else {
                artifacts
            }
        ));
    }

    body.push_str("\n### Approvals\n\n");
    let consumptions = envelope.consumptions.as_deref().unwrap_or_default();
    if consumptions.is_empty() {
        body.push_str("- none recorded\n");
    }
    for consumption in consumptions {
        let approver = approvers
            .get(&consumption.approval_id)
            .map(String::as_str)
            .unwrap_or("(unknown)");
        body.push_str(&format!(
            "- gate `{}`: approval `{}` of `{}` granted by `{}`, consumed at {} by `{}`\n",
            consumption.gate,
            consumption.approval_id,
            consumption.approved_digest,
            approver,
            consumption.consumed_at.to_rfc3339(),
            consumption.consumer_key,
        ));
    }

    body.push_str(&format!(
        "\n### Verify locally\n\n```\nsalsa verify-chain\nsalsa evidence {request_id} --verify\n```\n"
    ));
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_title_parses_the_boundary_grammar() {
        let ticket = b"# SALSA-2-13-05: Publication admission\n\nBody text.\n";
        assert_eq!(
            ticket_title(ticket).unwrap(),
            "SALSA-2-13-05: Publication admission"
        );
        for bad in [
            &b"No heading"[..],
            b"## SALSA-2-13-05: deep heading",
            b"# MISSINGCOLON title",
            b"# ID-WITH SPACE: title",
            b"# SALSA-2-13-05:   ",
            b"",
        ] {
            assert!(ticket_title(bad).is_err(), "{bad:?} must refuse");
        }
        assert!(ticket_title(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn marker_and_branch_are_deterministic() {
        let id = Uuid::from_u128(7);
        assert_eq!(
            publication_marker(id),
            format!("<!-- salsa-publication:{id} -->")
        );
        assert_eq!(publication_branch(id), format!("salsa/{id}"));
    }
}
