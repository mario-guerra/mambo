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
use std::process::Command;

use chrono::{DateTime, Utc};
use evidence::{ChainVerification, EvidenceRecord, EvidenceStore};
use gh::persistence::PublicationLedger;
use gh::publish::{PublishContext, PublishTarget, publish};
use gh::scan::ScannerConfig;
use identity::IdentityPolicy;
use sqlx::PgPool;
use uuid::Uuid;

pub use merge::record;
pub use merge::{
    Autonomy, Engine, EngineError, MergeBars, MergeDecision, MergeReport, MergeVerdict, Predicate,
    TrackRecord, WorkflowType,
};

/// Environment switch for the serial disjoint merge queue. The queue is
/// enabled by default and disabled only by the exact value `0` (matching
/// the existing `mambo merge` parsing in `crates/mambo-cli/src/merge.rs`).
pub const MERGE_QUEUE_DISJOINT_ENV: &str = "MAMBO_MERGE_QUEUE_DISJOINT";

/// The maximum number of transient-retry attempts after the initial
/// auto-merge attempt. `2` retries means at most three attempts total.
pub const TRANSIENT_MERGE_RETRY_LIMIT: u32 = 2;

/// Fixed backoff between transient auto-merge attempts.
pub const TRANSIENT_MERGE_BACKOFF: std::time::Duration = std::time::Duration::from_secs(2);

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
/// reviewable. The serial disjoint merge queue is enabled by default
/// (`MAMBO_MERGE_QUEUE_DISJOINT=0` disables it), matching the autonomous
/// delivery path. The caller narrates the report; this function writes
/// only the records the engine has always written.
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
    let engine = decide_merge_engine(pool.clone(), repository_root, publish_repository)?;
    engine.decide(request_id, now).await
}

/// Builds the merge engine [`decide_merge`] drives: the bar file loaded
/// from `repository_root`, merging into `publish_repository`, with the
/// serial disjoint merge queue enabled by default
/// (`MAMBO_MERGE_QUEUE_DISJOINT=0` disables it).
///
/// # Errors
/// As [`merge::Engine::new`].
pub fn decide_merge_engine(
    pool: PgPool,
    repository_root: &Path,
    publish_repository: &Path,
) -> Result<Engine, EngineError> {
    Engine::new(pool, repository_root, publish_repository)
        .map(|engine| engine.with_disjoint_merge_queue(disjoint_merge_queue_enabled()))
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

/// Whether the serial disjoint merge queue is enabled for this process.
/// The queue is on by default and disabled only by
/// `MAMBO_MERGE_QUEUE_DISJOINT=0`.
#[must_use]
pub fn disjoint_merge_queue_enabled() -> bool {
    disjoint_merge_queue_enabled_from(std::env::var(MERGE_QUEUE_DISJOINT_ENV).ok().as_deref())
}

/// Pure form of [`disjoint_merge_queue_enabled`], kept separate so the
/// default-on/only-zero-off behaviour is testable without mutating process
/// environment state.
#[must_use]
pub fn disjoint_merge_queue_enabled_from(raw: Option<&str>) -> bool {
    raw.is_none_or(|value| value.trim() != "0")
}

/// Why an execution take does not need an auto-merge attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoMergeSkip {
    /// An existing terminal merge record already exists for the take.
    TerminalMergeEvidence(TerminalMergeEvidence),
    /// The take has no accepted terminal execute envelope.
    NotAccepted,
    /// The take has no publication-ledger record.
    NotPublished,
}

impl AutoMergeSkip {
    /// The operator-facing reason word.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TerminalMergeEvidence(_) => "terminal-merge-evidence",
            Self::NotAccepted => "not-accepted",
            Self::NotPublished => "not-published",
        }
    }
}

/// The existing merge evidence that closes a take to further attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalMergeEvidence {
    /// `merge.event=performed` is on the chain.
    Performed,
    /// `merge.decision=hold-for-human` is on the chain.
    HeldForHuman,
}

impl TerminalMergeEvidence {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Performed => "performed",
            Self::HeldForHuman => "hold-for-human",
        }
    }
}

/// The deterministic outcome of one auto-merge attempt for an accepted,
/// published execution take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoMergeOutcome {
    /// The take was already terminal, not accepted, not published, or the
    /// checkout was dirty. No merge evaluation happened.
    Skipped(AutoMergeSkip),
    /// The merge engine performed the merge (or sampled merge).
    Merged { merge_commit: String, sampled: bool },
    /// The merge engine recorded a `hold-for-human` verdict. Never bypassed
    /// into an automatic merge.
    HeldForHuman { verdict_digest: String },
    /// A deterministic, non-transient failure: conflict, invalid ref,
    /// policy refusal, or another refusal that retrying cannot change.
    DeterministicFailure { detail: String },
    /// A transient git/IO/database failure. The caller may retry; this
    /// single-attempt helper records no terminal evidence.
    TransientFailure { detail: String },
}

/// How an auto-merge failure should be treated by the retry policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeFailureKind {
    Deterministic,
    Transient,
}

/// Reads the existing terminal merge evidence off a take's evidence chain.
///
/// Only records the merge engine itself writes count: a performed merge
/// (`merge.event=performed`) or a held verdict
/// (`merge.decision=hold-for-human`). A take carrying either is skipped
/// without re-evaluation or retry.
#[must_use]
pub fn terminal_merge_evidence(records: &[EvidenceRecord]) -> Option<TerminalMergeEvidence> {
    let events = merge::record::scan_events(records);
    if events
        .iter()
        .any(|event| event.event == merge::record::MergeEvent::Performed)
    {
        return Some(TerminalMergeEvidence::Performed);
    }
    if events
        .iter()
        .any(|event| event.decision == Some(merge::MergeDecision::HoldForHuman))
    {
        return Some(TerminalMergeEvidence::HeldForHuman);
    }
    None
}

/// Whether the take's newest declared-v2 execute terminal is accepted.
#[must_use]
pub fn terminal_execution_accepted(request_id: Uuid, records: &[EvidenceRecord]) -> bool {
    merge::record::terminal_execute_envelope(request_id, records).is_some_and(|terminal| {
        merge::record::evidence_facts(&terminal, true, true, true).terminal_outcome_accepted
    })
}

/// The deterministic preflight order: terminal evidence wins over every
/// other condition (no re-evaluation, no retry), then acceptance and
/// publication. A dirty local checkout is handled as a deterministic
/// failure by [`delivery_auto_merge_once`], never as a retry.
#[must_use]
pub fn auto_merge_skip_reason(
    records: &[EvidenceRecord],
    accepted: bool,
    published: bool,
) -> Option<AutoMergeSkip> {
    if let Some(evidence) = terminal_merge_evidence(records) {
        return Some(AutoMergeSkip::TerminalMergeEvidence(evidence));
    }
    if !accepted {
        return Some(AutoMergeSkip::NotAccepted);
    }
    if !published {
        return Some(AutoMergeSkip::NotPublished);
    }
    None
}

/// Whether `path` is a working checkout with unstaged tracked changes.
/// A bare repository has no work tree and answers `false`. Untracked files
/// and submodule state are ignored, matching the existing watchdog guard.
///
/// # Errors
/// Returns the git invocation failure; callers treat it as transient.
pub fn local_checkout_has_unstaged_tracked_changes(path: &Path) -> Result<bool, String> {
    let inside = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--is-inside-work-tree"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| format!("spawning git rev-parse failed: {error}"))?;
    if !inside.status.success() {
        return Err(format!(
            "git rev-parse failed in {}: {}",
            path.display(),
            String::from_utf8_lossy(&inside.stderr).trim()
        ));
    }
    if String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return Ok(false);
    }
    let status = Command::new("git")
        .arg("-C")
        .arg(path)
        .args([
            "status",
            "--porcelain",
            "--untracked-files=no",
            "--ignore-submodules",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| format!("spawning git status failed: {error}"))?;
    if !status.status.success() {
        return Err(format!(
            "git status failed in {}: {}",
            path.display(),
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    Ok(!String::from_utf8_lossy(&status.stdout).trim().is_empty())
}

/// Maps a merge-engine error onto the bounded retry policy. Refusals and
/// not-found errors are deterministic; among infrastructure errors, git
/// conflicts, invalid refs, dirty worktrees, and related fail-closed
/// refusals are deterministic while database/transport/IO failures are
/// transient.
#[must_use]
pub fn classify_merge_failure(error: &EngineError) -> MergeFailureKind {
    match error {
        EngineError::Refused(_) | EngineError::NotFound(_) => MergeFailureKind::Deterministic,
        EngineError::Failed(detail) => {
            let lower = detail.to_ascii_lowercase();
            let deterministic = lower.contains("conflict")
                || lower.contains("merge-tree")
                || lower.contains("invalid ref")
                || lower.contains("not a valid")
                || lower.contains("couldn't find remote ref")
                || lower.contains("could not find remote ref")
                || lower.contains("not a git repository")
                || lower.contains("does not appear to be a git repository")
                || lower.contains("dirty")
                || lower.contains("unrelated histories")
                || lower.contains("non-fast-forward")
                || lower.contains("ambiguous argument")
                || lower.contains("unknown revision")
                || lower.contains("bad revision")
                || lower.contains("needed a single revision");
            if deterministic {
                MergeFailureKind::Deterministic
            } else {
                MergeFailureKind::Transient
            }
        }
    }
}

fn auto_merge_failure(error: EngineError) -> AutoMergeOutcome {
    let detail = error.to_string();
    match classify_merge_failure(&error) {
        MergeFailureKind::Deterministic => AutoMergeOutcome::DeterministicFailure { detail },
        MergeFailureKind::Transient => AutoMergeOutcome::TransientFailure { detail },
    }
}

/// Converts an engine report into the auto-merge outcome. A performed
/// merge is `Merged`; a hold (including a post-verdict base-drift park) is
/// `HeldForHuman` and is never converted into an automatic merge.
#[must_use]
pub fn auto_merge_outcome_from_report(report: MergeReport) -> AutoMergeOutcome {
    if let Some(facts) = &report.merged {
        return AutoMergeOutcome::Merged {
            merge_commit: facts.merge_commit.clone(),
            sampled: report.verdict.sampled,
        };
    }
    if report.execution_refusal.is_some() || report.verdict.decision == MergeDecision::HoldForHuman
    {
        return AutoMergeOutcome::HeldForHuman {
            verdict_digest: report.verdict.verdict_digest,
        };
    }
    AutoMergeOutcome::DeterministicFailure {
        detail: format!(
            "merge engine returned no merge for {:?} verdict without an execution refusal",
            report.verdict.decision
        ),
    }
}

/// The decision core of [`delivery_auto_merge_once`]. The preflight
/// checks run in order: terminal merge evidence wins over everything (no
/// re-evaluation or retry), then acceptance, publication, and finally the
/// clean-checkout precondition (a dirty checkout is a deterministic
/// failure, never retried). Only after all preflight checks does the
/// injected merge attempt run.
async fn auto_merge_decision<F, Fut>(
    records: &[EvidenceRecord],
    accepted: bool,
    published: bool,
    dirty_checkout: bool,
    attempt: F,
) -> AutoMergeOutcome
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<MergeReport, EngineError>>,
{
    if let Some(reason) = auto_merge_skip_reason(records, accepted, published) {
        return AutoMergeOutcome::Skipped(reason);
    }
    if dirty_checkout {
        return AutoMergeOutcome::DeterministicFailure {
            detail: "local publication checkout has unstaged tracked changes".to_owned(),
        };
    }
    match attempt().await {
        Ok(report) => auto_merge_outcome_from_report(report),
        Err(error) => auto_merge_failure(error),
    }
}

/// Runs exactly one deterministic auto-merge attempt for an accepted,
/// published execution take.
///
/// The preflight checks run in order: existing terminal merge evidence is
/// skipped without re-evaluation or retry; the take must have an accepted
/// terminal execute envelope and a publication record; the local checkout
/// must have no unstaged tracked changes. Only then does the configured
/// merge engine evaluate and act, with the disjoint merge queue enabled by
/// default (`MAMBO_MERGE_QUEUE_DISJOINT=0` disables it). A `hold-for-human`
/// verdict is returned as held; deterministic failures are classified as
/// deterministic and transient failures are returned without terminal
/// recording so the caller can retry.
pub async fn delivery_auto_merge_once(
    pool: &PgPool,
    repository_root: &Path,
    publish_repository: &Path,
    request_id: Uuid,
    now: DateTime<Utc>,
) -> AutoMergeOutcome {
    let records = match EvidenceStore::new(pool.clone())
        .get_by_request_id(&request_id.to_string())
        .await
    {
        Ok(records) => records,
        Err(error) => {
            return AutoMergeOutcome::TransientFailure {
                detail: format!("evidence query failed: {error}"),
            };
        }
    };
    if let Some(evidence) = terminal_merge_evidence(&records) {
        return AutoMergeOutcome::Skipped(AutoMergeSkip::TerminalMergeEvidence(evidence));
    }
    let accepted = terminal_execution_accepted(request_id, &records);
    let published = if accepted {
        match PublicationLedger::new(pool.clone()).get(request_id).await {
            Ok(record) => record.is_some(),
            Err(error) => {
                return AutoMergeOutcome::TransientFailure {
                    detail: format!("publication ledger read failed: {error}"),
                };
            }
        }
    } else {
        false
    };
    let dirty_checkout = if accepted && published {
        match local_checkout_has_unstaged_tracked_changes(publish_repository) {
            Ok(dirty) => dirty,
            Err(error) => {
                return AutoMergeOutcome::TransientFailure {
                    detail: format!("checkout cleanliness check failed: {error}"),
                };
            }
        }
    } else {
        false
    };
    let disjoint = disjoint_merge_queue_enabled();
    auto_merge_decision(&records, accepted, published, dirty_checkout, || async {
        let engine = Engine::new(pool.clone(), repository_root, publish_repository)?
            .with_disjoint_merge_queue(disjoint);
        engine.decide(request_id, now).await
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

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

    fn evidence_record(request_id: Uuid, seq: i64, measures: &[&str]) -> EvidenceRecord {
        let quoted = measures
            .iter()
            .map(|measure| format!("\"{measure}\""))
            .collect::<Vec<_>>()
            .join(",");
        let envelope = format!(
            concat!(
                "{{\"schema_version\":\"evidence-envelope.v2\",",
                "\"request_id\":\"{request_id}\",",
                "\"request_type\":\"execute\",",
                "\"provenance\":{{\"workflow_version\":\"test\",\"policy_version\":\"test\"}},",
                "\"stages\":[],",
                "\"policy\":{{\"risk_tier\":\"T0\",\"decisions\":[]}},",
                "\"economics\":{{\"model_cost_usd\":0.0,\"budget_utilization\":0.0}},",
                "\"outcome\":{{\"status\":\"accepted\",\"acceptance_basis\":[\"merged-unmodified\"],",
                "\"measures\":[{measures}]}}}}"
            ),
            request_id = request_id,
            measures = quoted
        );
        EvidenceRecord {
            seq,
            request_id: request_id.to_string(),
            prev_record_hash: "0".repeat(64),
            record_hash: format!("{seq:064x}"),
            envelope: envelope.into_bytes(),
        }
    }

    fn accepted_record(request_id: Uuid) -> EvidenceRecord {
        evidence_record(request_id, 1, &[])
    }

    /// The queue is on by default and off only for the explicit `0`
    /// switch; all other values keep the default posture.
    #[test]
    fn disjoint_merge_queue_defaults_on_and_only_zero_disables_it() {
        assert!(disjoint_merge_queue_enabled_from(None));
        assert!(disjoint_merge_queue_enabled_from(Some("1")));
        assert!(disjoint_merge_queue_enabled_from(Some("true")));
        assert!(!disjoint_merge_queue_enabled_from(Some("0")));
        assert!(!disjoint_merge_queue_enabled_from(Some(" 0 ")));
    }

    /// Existing terminal merge evidence wins over every other preflight
    /// condition: a held take is never re-evaluated, retried, or turned
    /// into an automatic merge, and a performed take is never re-run.
    #[test]
    fn terminal_merge_evidence_skips_performed_and_hold_without_reevaluation() {
        let request_id = Uuid::now_v7();
        let performed = vec![
            accepted_record(request_id),
            evidence_record(
                request_id,
                2,
                &["merge.event=performed", "merge.commit=abc"],
            ),
        ];
        assert_eq!(
            terminal_merge_evidence(&performed),
            Some(TerminalMergeEvidence::Performed)
        );
        assert_eq!(
            auto_merge_skip_reason(&performed, true, true),
            Some(AutoMergeSkip::TerminalMergeEvidence(
                TerminalMergeEvidence::Performed
            ))
        );

        let held = vec![
            accepted_record(request_id),
            evidence_record(
                request_id,
                2,
                &["merge.event=verdict", "merge.decision=hold-for-human"],
            ),
        ];
        assert_eq!(
            terminal_merge_evidence(&held),
            Some(TerminalMergeEvidence::HeldForHuman)
        );
        // Even an otherwise-eligible take is skipped because the hold is
        // terminal evidence; no caller can reach the merge engine for it.
        assert_eq!(
            auto_merge_skip_reason(&held, true, true),
            Some(AutoMergeSkip::TerminalMergeEvidence(
                TerminalMergeEvidence::HeldForHuman
            ))
        );
        assert_eq!(
            terminal_merge_evidence(&[accepted_record(request_id)]),
            None
        );
    }

    /// Preflight refuses a non-accepted take and an unpublished take, in
    /// that deterministic order.
    #[test]
    fn preflight_checks_acceptance_and_publication() {
        let request_id = Uuid::now_v7();
        let records = vec![accepted_record(request_id)];
        assert_eq!(
            auto_merge_skip_reason(&records, false, true),
            Some(AutoMergeSkip::NotAccepted)
        );
        assert_eq!(
            auto_merge_skip_reason(&records, true, false),
            Some(AutoMergeSkip::NotPublished)
        );
        assert_eq!(auto_merge_skip_reason(&records, true, true), None);
    }

    /// The accepted-terminal reader checks the execute envelope's declared
    /// status rather than trusting a parsed record's presence.
    #[test]
    fn accepted_terminal_reader_reflects_the_declared_status() {
        let request_id = Uuid::now_v7();
        let records = vec![accepted_record(request_id)];
        assert!(terminal_execution_accepted(request_id, &records));

        let rejected_json = format!(
            "{{\"schema_version\":\"evidence-envelope.v2\",\"request_id\":\"{request_id}\",\
             \"request_type\":\"execute\",\"provenance\":{{\"workflow_version\":\"test\",\
             \"policy_version\":\"test\"}},\"stages\":[],\"policy\":{{\"risk_tier\":\"T0\",\
             \"decisions\":[]}},\"economics\":{{\"model_cost_usd\":0.0,\
             \"budget_utilization\":0.0}},\"outcome\":{{\"status\":\"rejected\"}}}}"
        );
        let rejected = vec![EvidenceRecord {
            seq: 1,
            request_id: request_id.to_string(),
            prev_record_hash: "0".repeat(64),
            record_hash: "1".repeat(64),
            envelope: rejected_json.into_bytes(),
        }];
        assert!(!terminal_execution_accepted(request_id, &rejected));
    }

    /// Classification separates deterministic fail-closed refusals from
    /// transient infrastructure failures so the caller's retry policy is
    /// decided by the error, not by ad-hoc string checks at call sites.
    #[test]
    fn merge_failures_classify_deterministic_versus_transient() {
        assert_eq!(
            classify_merge_failure(&EngineError::Refused("bar refused".to_owned())),
            MergeFailureKind::Deterministic
        );
        assert_eq!(
            classify_merge_failure(&EngineError::NotFound("none".to_owned())),
            MergeFailureKind::Deterministic
        );
        assert_eq!(
            classify_merge_failure(&EngineError::Failed(
                "git merge-tree --write-tree main pub exited with 1: CONFLICT (content)".to_owned()
            )),
            MergeFailureKind::Deterministic
        );
        assert_eq!(
            classify_merge_failure(&EngineError::Failed(
                "git fetch exited with 128: couldn't find remote ref refs/heads/pub".to_owned()
            )),
            MergeFailureKind::Deterministic
        );
        assert_eq!(
            classify_merge_failure(&EngineError::Failed(
                "git push exited with 1: failed to push some refs".to_owned()
            )),
            MergeFailureKind::Transient
        );
        assert_eq!(
            classify_merge_failure(&EngineError::Failed(
                "evidence database error: connection reset by peer".to_owned()
            )),
            MergeFailureKind::Transient
        );
    }

    struct TempTree(PathBuf);

    impl TempTree {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "mambo-delivery-test-{}-{}",
                std::process::id(),
                Uuid::now_v7()
            ));
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .expect("spawn git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Minimal executor for the delivery crate's synchronous tests (the
    /// crate intentionally has no tokio dependency; its decision futures
    /// here are always immediately ready).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, Waker};
        let mut context = Context::from_waker(Waker::noop());
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(value) => return value,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// Preflight is ordered and blocking: terminal evidence, a
    /// non-accepted take, an unpublished take, and a dirty checkout each
    /// return without ever invoking the merge attempt.
    #[test]
    fn auto_merge_decision_never_calls_attempt_when_preflight_blocks() {
        let request_id = Uuid::now_v7();
        let records = vec![accepted_record(request_id)];

        let held = vec![
            accepted_record(request_id),
            evidence_record(
                request_id,
                2,
                &["merge.event=verdict", "merge.decision=hold-for-human"],
            ),
        ];
        let outcome = block_on(auto_merge_decision(&held, true, true, false, || async {
            panic!("terminal hold evidence must not reach the merge attempt")
        }));
        assert_eq!(
            outcome,
            AutoMergeOutcome::Skipped(AutoMergeSkip::TerminalMergeEvidence(
                TerminalMergeEvidence::HeldForHuman
            ))
        );

        let outcome = block_on(auto_merge_decision(
            &records,
            false,
            true,
            false,
            || async { panic!("an unaccepted take must not reach the merge attempt") },
        ));
        assert_eq!(
            outcome,
            AutoMergeOutcome::Skipped(AutoMergeSkip::NotAccepted)
        );

        let outcome = block_on(auto_merge_decision(
            &records,
            true,
            false,
            false,
            || async { panic!("an unpublished take must not reach the merge attempt") },
        ));
        assert_eq!(
            outcome,
            AutoMergeOutcome::Skipped(AutoMergeSkip::NotPublished)
        );

        let outcome = block_on(auto_merge_decision(&records, true, true, true, || async {
            panic!("a dirty checkout must not reach the merge attempt")
        }));
        assert!(matches!(
            outcome,
            AutoMergeOutcome::DeterministicFailure { .. }
        ));
    }

    /// Once preflight clears, the merge attempt runs and its error
    /// classification is returned as deterministic or transient.
    #[test]
    fn auto_merge_decision_classifies_attempt_errors() {
        let request_id = Uuid::now_v7();
        let records = vec![accepted_record(request_id)];
        let outcome = block_on(auto_merge_decision(&records, true, true, false, || async {
            Err(EngineError::Refused("bar refused".to_owned()))
        }));
        assert!(matches!(
            outcome,
            AutoMergeOutcome::DeterministicFailure { .. }
        ));

        let outcome = block_on(auto_merge_decision(&records, true, true, false, || async {
            Err(EngineError::Failed(
                "evidence database error: connection reset".to_owned(),
            ))
        }));
        assert!(matches!(outcome, AutoMergeOutcome::TransientFailure { .. }));
    }

    /// The clean-checkout precondition is a real git query: a clean work
    /// tree passes, an unstaged tracked change blocks, an untracked file
    /// is ignored, and a bare repository (no work tree) passes.
    #[test]
    fn clean_checkout_guard_detects_only_unstaged_tracked_changes() {
        let tree = TempTree::new();
        let work = tree.path().join("work");
        fs::create_dir_all(&work).expect("work dir");
        git(&work, &["init", "-q"]);
        fs::write(work.join("tracked.txt"), "one\n").expect("write");
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "seed"]);
        assert!(!local_checkout_has_unstaged_tracked_changes(&work).expect("clean query"));

        // Untracked files are not tracked changes.
        fs::write(work.join("untracked.txt"), "new\n").expect("write");
        assert!(!local_checkout_has_unstaged_tracked_changes(&work).expect("untracked ignored"));
        fs::remove_file(work.join("untracked.txt")).expect("cleanup");

        // An unstaged change to a tracked file blocks auto-merge.
        fs::write(work.join("tracked.txt"), "two\n").expect("write");
        assert!(local_checkout_has_unstaged_tracked_changes(&work).expect("dirty query"));
        git(&work, &["checkout", "--", "tracked.txt"]);

        let bare = tree.path().join("target.git");
        let output = Command::new("git")
            .args(["init", "-q", "--bare", bare.to_str().expect("utf8")])
            .output()
            .expect("init bare");
        assert!(output.status.success());
        assert!(!local_checkout_has_unstaged_tracked_changes(&bare).expect("bare has no worktree"));
    }
}
