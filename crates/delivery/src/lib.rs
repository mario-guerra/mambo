//! The delivery layer: publish an accepted execution and drive its
//! bars-gated merge, as one library both operator surfaces and the
//! orchestration endpoint share.
//!
//! This crate exists to break a crate cycle, not to own policy. The
//! publication pipeline stays in [`gh::publish`] (scanners included) and
//! the merge decision stays in [`merge::Engine`] (the frozen
//! `config/merge-bars.v1.toml` governs); `delivery` composes them with
//! exactly the prerequisites the `mambo publish` / `mambo merge` verbs
//! have always enforced — whole-chain verification before any
//! publication step, repository-pinned identity policy, pinned scanner
//! configuration — so an autonomous invocation writes the identical
//! durable records a human invocation writes. Nothing here can relax a
//! bar: a `hold-for-human` verdict, a sampling obligation, and an unmet
//! predicate all surface exactly as they do on the CLI.
//!
//! Sits strictly below `orchestration` in the dependency graph:
//! `mambo-cli` and `orchestration` both depend on `delivery`;
//! `delivery` depends only on `gh`, `merge`, `evidence`, and `identity`.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use evidence::{ChainVerification, EvidenceStore};
use gh::publish::{PublishContext, PublishTarget, publish};
use gh::scan::ScannerConfig;
use identity::IdentityPolicy;
use sqlx::PgPool;
use uuid::Uuid;

pub use merge::{Engine, EngineError, MergeBars, MergeReport};

/// The environment variable naming the local publication target — the
/// same repository `mambo publish --target local` pushes to and
/// `mambo merge` merges into. Absent ⇒ the delivery layer is off and
/// publish/merge stay operator verbs.
pub const LOCAL_PUBLISH_REPO_ENV: &str = "MAMBO_LOCAL_PUBLISH_REPO";

/// The repository-pinned identity policy file, relative to the
/// repository root.
pub const IDENTITY_CONFIG_RELATIVE_PATH: &str = "config/identity.v1.toml";

/// Loads the identity policy from the repository root — the same file the
/// CLI loads via `git rev-parse`; the server side receives the root from
/// its trusted runtime configuration.
///
/// # Errors
/// Returns the fail-closed load/validation refusal.
pub fn load_identity_policy(repository_root: &Path) -> Result<IdentityPolicy, String> {
    let path = repository_root.join(IDENTITY_CONFIG_RELATIVE_PATH);
    IdentityPolicy::load(&path).map_err(|error| error.to_string())
}

/// Resolves and validates the local publication target (SALSA-3-08):
/// the value must be set and must name an existing directory — a bare
/// repository or a working clone.
///
/// # Errors
/// Returns the exact refusal sentence the `mambo publish` verb has
/// always printed, so both surfaces refuse identically.
pub fn validate_local_repository(raw: Option<&str>) -> Result<PathBuf, String> {
    let raw = raw.ok_or_else(|| {
        format!(
            "{LOCAL_PUBLISH_REPO_ENV} is not set; the local publication target needs the path \
             of a local Git repository (bare or working clone)"
        )
    })?;
    if raw.trim().is_empty() {
        return Err(format!("{LOCAL_PUBLISH_REPO_ENV} is set but empty"));
    }
    let path = PathBuf::from(raw);
    if !path.is_dir() {
        return Err(format!(
            "{LOCAL_PUBLISH_REPO_ENV}={raw} does not name an existing directory"
        ));
    }
    Ok(path)
}

/// The durable facts of one (possibly adopted) local publication.
#[derive(Debug, Clone)]
pub struct PublishedExecution {
    pub request_id: Uuid,
    /// The publication branch (`mambo/<request-id>`).
    pub branch: String,
    /// The publication head commit.
    pub head_sha: String,
    /// The result-tree digest the publication binds.
    pub result_tree_digest: String,
    /// True when an identical prior publication was adopted instead of
    /// re-executed — the idempotent replay.
    pub reused: bool,
}

/// Publishes one accepted execution to the local publication target,
/// enforcing every prerequisite the `mambo publish` verb enforces, in
/// the same order: whole-chain verification, evidence presence, the
/// repository-pinned identity policy, and the pinned scanner
/// configuration (gitleaks + cargo-deny run inside publication
/// admission, fail-closed). Idempotent: a second attempt adopts the
/// existing publication record (`reused = true`) and mutates nothing.
///
/// # Errors
/// Returns the fail-closed refusal or failure diagnostic; nothing was
/// published when an error returns (except the documented
/// revocation-failure shape, which cannot occur on the credential-free
/// local target).
pub async fn publish_execution(
    pool: &PgPool,
    repository_root: &Path,
    publish_repository: &Path,
    request_id: Uuid,
) -> Result<PublishedExecution, String> {
    // The whole-chain verification happens here, before any publication
    // step: the pipeline receives envelope bytes that are already trusted.
    match evidence::verify_chain(pool)
        .await
        .map_err(|error| format!("evidence chain verification failed: {error}"))?
    {
        ChainVerification::Clean { .. } => {}
        ChainVerification::Broken(chain_break) => {
            return Err(format!(
                "evidence chain is broken at seq {}: {}",
                chain_break.seq,
                chain_break.reason.as_str()
            ));
        }
    }
    let records = EvidenceStore::new(pool.clone())
        .get_by_request_id(&request_id.to_string())
        .await
        .map_err(|error| format!("evidence query failed: {error}"))?;
    if records.is_empty() {
        return Err(format!("no evidence recorded for request {request_id}"));
    }
    let policy = load_identity_policy(repository_root)
        .map_err(|error| format!("identity policy is not loadable: {error}"))?;
    // SALSA-3-02: the pinned scanner configuration is mandatory; a host
    // without the committed policy files cannot publish.
    let scanners = ScannerConfig::resolve(repository_root)
        .map_err(|error| format!("scanner configuration is not loadable: {error}"))?;
    let bytes: Vec<Vec<u8>> = records.into_iter().map(|record| record.envelope).collect();
    let facts = publish(PublishContext {
        request_id,
        target: PublishTarget::Local {
            repository: publish_repository,
        },
        policy: &policy,
        pool: pool.clone(),
        evidence: &bytes,
        scanners: &scanners,
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(PublishedExecution {
        request_id,
        branch: facts.record.branch.clone(),
        head_sha: facts.record.head_sha.clone(),
        result_tree_digest: facts.record.result_tree_digest.clone(),
        reused: facts.reused,
    })
}

/// Evaluates and acts on the merge of one published execution through
/// [`merge::Engine::decide`]: verdict recorded before acting, bars
/// (frozen `config/merge-bars.v1.toml`) govern, a `hold-for-human`
/// verdict parks rather than merges, and a sampled merge stays
/// reviewable. The caller narrates the report; this function writes only
/// the records the engine has always written.
///
/// # Errors
/// As [`merge::Engine::decide`]. A hold is a success, not an error.
pub async fn decide_merge(
    pool: &PgPool,
    repository_root: &Path,
    publish_repository: &Path,
    request_id: Uuid,
    now: DateTime<Utc>,
) -> Result<MergeReport, EngineError> {
    let engine = Engine::new(pool.clone(), repository_root, publish_repository)?;
    engine.decide(request_id, now).await
}

/// The digest of the newest recorded merge verdict of a request, when
/// one exists. An existing verdict on a still-unmerged request means the
/// engine already decided and parked (or a crash landed between verdict
/// and merge): the release belongs to a human (`mambo merge approve`),
/// never to a second autonomous decide — which would append a duplicate
/// verdict record on every poll.
///
/// # Errors
/// Returns the evidence-read failure.
pub async fn recorded_merge_verdict(
    pool: &PgPool,
    request_id: Uuid,
) -> Result<Option<String>, String> {
    let records = EvidenceStore::new(pool.clone())
        .get_by_request_id(&request_id.to_string())
        .await
        .map_err(|error| format!("evidence query failed: {error}"))?;
    Ok(merge::record::latest_verdict_digest(&records, request_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The validation refusals are the exact sentences the `mambo publish`
    /// verb has always printed (MAMBO-5-09 parity).
    #[test]
    fn local_repository_validation_refuses_missing_empty_and_nonexistent() {
        assert!(
            validate_local_repository(None)
                .expect_err("missing refuses")
                .contains("is not set")
        );
        assert!(
            validate_local_repository(Some("  "))
                .expect_err("empty refuses")
                .contains("set but empty")
        );
        assert!(
            validate_local_repository(Some("/nonexistent/mambo-local-target"))
                .expect_err("nonexistent refuses")
                .contains("does not name an existing directory")
        );
        let dir = std::env::temp_dir();
        let validated = validate_local_repository(Some(dir.to_str().expect("utf-8 temp dir")))
            .expect("an existing directory validates");
        assert_eq!(validated, dir);
    }
}
