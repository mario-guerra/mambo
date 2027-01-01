//! The Postgres state machine + resume loop (ADR-0014 §S2).
//!
//! This module replaces the Restate driver: durable run state lives in the
//! `run_state` projection (the evidence chain remains the system of
//! record), and a single resume loop scans for in-flight runs at startup
//! and on a poll interval, re-entering the next step by calling the SAME
//! stage-machine logic the Restate handlers called.
//!
//! Crash-safety discipline (N1): every durable effect behind a drive —
//! approval consumption, operation rows, claims, planning-operation
//! completion reuse (B1), terminal evidence appends — is idempotent under
//! the durable request identity, and the run-state row is advanced
//! strictly AFTER those writes. A crash at any point leaves the row
//! `in_flight`; the next pass re-derives from durable records and
//! converges on byte-identical evidence, re-buying at most one stage.
//!
//! Exactly-once starts: rows are enqueued `ON CONFLICT DO NOTHING` under
//! the same run keys the Restate deployment used as workflow keys, in the
//! same transaction as (intake) or derived deterministically from (the
//! dispatch driver) the durable records that authorize them.

use crate::{
    DurablePlanRequest, DurableProgramRequest, ProgramDispatchWorkflowRequest, autonomy,
    decomposition::{DecompositionMachine, validate_terminal_decomposition_envelope_for_mode},
    execution, plan_resume,
    program::{ProgramMachine, validate_terminal_program_envelope},
    program_dispatch,
    workflow::{PlanningMachine, TrustedRuntimeConfig, validate_terminal_envelope},
};
use artifact_store::ArtifactStore;
use evidence::{EvidenceStore, telemetry::Telemetry};
use run_state::{RunRow, RunStateStore, RunStatus, WorkflowKind};
use std::{path::Path, sync::Arc, time::Duration};
use uuid::Uuid;

/// Default poll interval between scans (ADR-0014 §S2: ~5-15 s).
pub const DEFAULT_POLL_SECONDS: u64 = 10;
/// Default failed-derivation budget before a run parks for an operator.
pub const DEFAULT_PARK_AFTER_ATTEMPTS: i32 = 20;
/// Rows considered per pass; the workload is human-paced, the loop is one
/// sequential worker, and a short pass keeps row claims fresh.
const SCAN_LIMIT: i64 = 32;

/// Everything one drive needs: the trusted runtime, the process-wide
/// artifact store (one pool, like the Restate endpoint held), and the
/// optional telemetry handle.
#[derive(Clone)]
pub struct EngineEnv {
    pub runtime: TrustedRuntimeConfig,
    pub store: ArtifactStore,
    pub telemetry: Arc<Option<Telemetry>>,
}

/// The outcome of one derivation step over one run row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveOutcome {
    /// The run finished (or reached a human decision); the row leaves the
    /// in-flight scan with this status and step summary.
    Done { status: RunStatus, step: String },
    /// The run took a non-terminal step (the dispatch driver awaiting a
    /// member); the row stays in flight and the loop re-enters next pass.
    InProgress { step: String },
    /// The derivation failed; the row stays in flight (bounded by the
    /// park-after attempt budget) and the next pass retries — safe because
    /// every durable effect is idempotent, cheap because completions are
    /// reused.
    Retry { error: String },
    /// The run reached a terminal merge failure that must not be retried:
    /// the failure was recorded on the take's evidence chain and the row
    /// parks for the operator.
    Parked { step: String, reason: String },
}

impl DriveOutcome {
    fn terminal(step: impl Into<String>) -> Self {
        Self::Done {
            status: RunStatus::Terminal,
            step: step.into(),
        }
    }

    fn awaiting_human(step: impl Into<String>) -> Self {
        Self::Done {
            status: RunStatus::AwaitingHuman,
            step: step.into(),
        }
    }

    fn retry(error: impl Into<String>) -> Self {
        Self::Retry {
            error: error.into(),
        }
    }
}

/// Appends validated terminal evidence through the factory writer
/// environment — the plain-function form of the retired
/// `EvidenceAppendService` handlers, preserving their idempotency modes
/// and the `MAMBO_EVIDENCE_COMMIT_FAILPOINT` fault-injection hook.
async fn append_evidence(bytes: &[u8], latest: bool) -> Result<(i64, String), String> {
    let url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let pool = sqlx::PgPool::connect(&url)
        .await
        .map_err(|error| format!("evidence database connect failed: {error}"))?;
    let store = EvidenceStore::new(pool.clone());
    let result = if latest {
        store.append_latest_idempotent(bytes).await
    } else {
        store.append_idempotent(bytes).await
    }
    .map_err(|error| error.to_string());
    pool.close().await;
    let (seq, hash) = result?;
    if !latest && let Ok(path) = std::env::var("MAMBO_EVIDENCE_COMMIT_FAILPOINT") {
        std::fs::write(path, b"committed").map_err(|error| error.to_string())?;
        tokio::time::sleep(Duration::from_secs(8)).await;
    }
    Ok((seq, hash))
}

/// The one process-wide async gate serializing every operation that can
/// update the local `refs/heads/main` branch. The execution-converged hook
/// and the program-dispatch sweep both acquire this same gate; no second
/// merge implementation or mutex is introduced.
static ENGINE_MERGE_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Acquires the engine-wide merge gate. Hold the guard for the full
/// duration of one operation that may touch local `refs/heads/main`.
pub async fn engine_merge_gate() -> tokio::sync::MutexGuard<'static, ()> {
    ENGINE_MERGE_GATE.lock().await
}

/// What the engine's retry-wrapped auto-merge step did for one take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoMergeTakeOutcome {
    Merged { merge_commit: String, sampled: bool },
    HeldForHuman { verdict_digest: String },
    Skipped(delivery::AutoMergeSkip),
    Parked { detail: String },
}

impl AutoMergeTakeOutcome {
    /// One operator-facing sentence for the step detail / log.
    #[must_use]
    pub fn detail(&self, request_id: Uuid) -> String {
        match self {
            Self::Merged {
                merge_commit,
                sampled,
            } => {
                if *sampled {
                    format!(
                        "auto-merged execution {request_id} as {merge_commit}; sampled for \
                         post-hoc review"
                    )
                } else {
                    format!("auto-merged execution {request_id} as {merge_commit}")
                }
            }
            Self::HeldForHuman { verdict_digest } => format!(
                "merge of execution {request_id} held for a human (verdict {verdict_digest})"
            ),
            Self::Skipped(reason) => format!(
                "auto-merge of execution {request_id} skipped ({})",
                reason.as_str()
            ),
            Self::Parked { detail } => {
                format!("auto-merge of execution {request_id} parked: {detail}")
            }
        }
    }
}

/// Runs the bounded transient-retry policy around one single-attempt
/// auto-merge function.
///
/// - Deterministic failures are recorded exactly once and parked with zero
///   retries.
/// - Transient failures record nothing on each failed attempt, sleep the
///   fixed backoff, and retry at most `max_retries` times (two retries =
///   three attempts total); exhaustion records the failure exactly once
///   and parks.
/// - Holds are returned untouched and never converted into a merge.
async fn run_auto_merge_with_retry<A, Fut, S, SFut, R, RFut>(
    mut attempt: A,
    mut sleep: S,
    mut record_failure: R,
    max_retries: u32,
    backoff: Duration,
) -> AutoMergeTakeOutcome
where
    A: FnMut() -> Fut,
    Fut: Future<Output = delivery::AutoMergeOutcome>,
    S: FnMut(Duration) -> SFut,
    SFut: Future<Output = ()>,
    R: FnMut(&str) -> RFut,
    RFut: Future<Output = Result<(), String>>,
{
    let mut retries = 0_u32;
    loop {
        match attempt().await {
            delivery::AutoMergeOutcome::Skipped(reason) => {
                return AutoMergeTakeOutcome::Skipped(reason);
            }
            delivery::AutoMergeOutcome::Merged {
                merge_commit,
                sampled,
            } => {
                return AutoMergeTakeOutcome::Merged {
                    merge_commit,
                    sampled,
                };
            }
            delivery::AutoMergeOutcome::HeldForHuman { verdict_digest } => {
                return AutoMergeTakeOutcome::HeldForHuman { verdict_digest };
            }
            delivery::AutoMergeOutcome::DeterministicFailure { detail } => {
                return AutoMergeTakeOutcome::Parked {
                    detail: record_failure_once(&mut record_failure, detail).await,
                };
            }
            delivery::AutoMergeOutcome::TransientFailure { detail } => {
                if retries < max_retries {
                    retries += 1;
                    sleep(backoff).await;
                    continue;
                }
                return AutoMergeTakeOutcome::Parked {
                    detail: record_failure_once(&mut record_failure, detail).await,
                };
            }
        }
    }
}

async fn record_failure_once<R, RFut>(record_failure: &mut R, detail: String) -> String
where
    R: FnMut(&str) -> RFut,
    RFut: Future<Output = Result<(), String>>,
{
    match record_failure(&detail).await {
        Ok(()) => detail,
        Err(error) => format!("{detail}; recording the failure also failed: {error}"),
    }
}

/// Writes the one terminal parked record for a deterministic or exhausted
/// auto-merge failure. Existing terminal merge evidence short-circuits and
/// returns its sequence, so a repeated call never appends a second record.
async fn record_merge_failure(
    pool: &sqlx::PgPool,
    repository_root: &Path,
    request_id: Uuid,
    detail: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<i64, String> {
    let store = EvidenceStore::new(pool.clone());
    let records = store
        .get_by_request_id(&request_id.to_string())
        .await
        .map_err(|error| error.to_string())?;
    if let Some(seq) = records
        .iter()
        .rfind(|record| delivery::terminal_merge_evidence(std::slice::from_ref(record)).is_some())
        .map(|record| record.seq)
    {
        return Ok(seq);
    }
    let terminal = delivery::record::terminal_execute_envelope(request_id, &records)
        .ok_or_else(|| format!("request {request_id} has no terminal execute envelope"))?;
    let bars = delivery::MergeBars::load_from_root(repository_root).ok();
    let envelope = auto_merge_failure_envelope(&terminal, bars.as_ref(), detail, now);
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| format!("merge failure envelope is not serializable: {error}"))?;
    store
        .append(&bytes)
        .await
        .map(|(seq, _)| seq)
        .map_err(|error| error.to_string())
}

/// The terminal parked record written for a deterministic (or exhausted
/// transient) auto-merge failure. It is a normal `merge.event=verdict`
/// record with `merge.decision=hold-for-human` (so every sweep skips it
/// without retry) plus a `merge.failure=auto-merge` marker and the failure
/// reason, and it validates against the frozen v2 evidence contract.
fn auto_merge_failure_envelope(
    terminal: &contracts::EvidenceEnvelopeV2,
    bars: Option<&delivery::MergeBars>,
    detail: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> contracts::EvidenceEnvelopeV2 {
    let tier = terminal.policy.risk_tier;
    let mut verdict = delivery::MergeVerdict {
        request_id: terminal.request_id,
        workflow: delivery::WorkflowType::ExecutionLoop.as_str().to_owned(),
        decision: delivery::MergeDecision::HoldForHuman,
        declared_tier: tier,
        actual_tier: tier,
        effective_tier: tier,
        declared_autonomy: delivery::Autonomy::Mandatory,
        effective_autonomy: delivery::Autonomy::Mandatory,
        satisfied: Vec::new(),
        unmet: Vec::new(),
        reasons: vec![format!("merge.auto-merge-failed:{detail}")],
        sampled: false,
        promotion_eligible: false,
        bars_version: bars.map_or_else(
            || "merge-bars.v1".to_owned(),
            |bars| bars.version().to_owned(),
        ),
        bars_digest: bars.map_or_else(String::new, |bars| bars.digest().to_owned()),
        verdict_digest: String::new(),
    };
    verdict.verdict_digest = verdict.recomputed_digest();
    let mut envelope = delivery::record::verdict_envelope(terminal, &verdict, now);
    if let Some(measures) = envelope.outcome.measures.as_mut() {
        measures.push(delivery::record::measure("failure", "auto-merge"));
    }
    envelope
}

/// Runs the bounded retry policy for one accepted published take through
/// the shared engine gate and the delivery layer's single-attempt helper.
pub(crate) async fn auto_merge_take(
    pool: &sqlx::PgPool,
    repository_root: &Path,
    publish_repository: &Path,
    request_id: Uuid,
    now: chrono::DateTime<chrono::Utc>,
) -> AutoMergeTakeOutcome {
    let attempt_pool = pool.clone();
    let attempt_root = repository_root.to_path_buf();
    let attempt_publish = publish_repository.to_path_buf();
    let record_pool = pool.clone();
    let record_root = repository_root.to_path_buf();
    run_auto_merge_with_retry(
        move || {
            let pool = attempt_pool.clone();
            let root = attempt_root.clone();
            let publish = attempt_publish.clone();
            async move {
                let _gate = engine_merge_gate().await;
                delivery::delivery_auto_merge_once(&pool, &root, &publish, request_id, now).await
            }
        },
        |duration| tokio::time::sleep(duration),
        move |detail| {
            let pool = record_pool.clone();
            let root = record_root.clone();
            let detail = detail.to_owned();
            async move {
                record_merge_failure(&pool, &root, request_id, &detail, chrono::Utc::now())
                    .await
                    .map(|_| ())
            }
        },
        delivery::TRANSIENT_MERGE_RETRY_LIMIT,
        delivery::TRANSIENT_MERGE_BACKOFF,
    )
    .await
}

/// The outcome of the autonomous delivery transition after one converged
/// execution: local publication when the ledger has no record, the
/// bars-gated auto-merge, checkout-mirror refresh after a performed
/// merge, and only then the plan-advance step. Every non-success outcome
/// stops fail-closed with no next-slice enqueue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutonomousDeliveryOutcome {
    /// Publication (when needed) succeeded and the merge was performed;
    /// the mirrors refreshed and the plan-advance step ran.
    Merged {
        merge_commit: String,
        published: bool,
        advance: autonomy::PlanAdvance,
    },
    /// Local publication was refused or failed (scanner finding,
    /// declaration guard refusal, or an I/O/database failure). The caller
    /// records the failure and parks without retrying.
    PublicationFailed { detail: String },
    /// The merge verdict held for a human; never converted into a merge
    /// and never followed by a plan advance.
    HeldForHuman { verdict_digest: String },
    /// The auto-merge preflight skipped the take (existing terminal merge
    /// evidence, not accepted, or not published).
    MergeSkipped(delivery::AutoMergeSkip),
    /// The merge attempt failed deterministically (or exhausted its
    /// transient retries); the take is parked.
    MergeParked { detail: String },
    /// The merge landed but the local checkout mirrors could not be
    /// refreshed to the merged head; no plan advance follows.
    MirrorRefreshFailed { detail: String },
    /// The mirrors refreshed but reserving/enqueuing the next slice
    /// failed; no slice was enqueued and the run parks.
    PlanAdvanceFailed { detail: String },
}

/// The one autonomous delivery transition, with every effect injected so
/// the ordering and fail-closed stops are testable without a database.
///
/// Order: publish locally only when `publication_needed` (the
/// `PublicationLedger` has no record for the execution) → run the
/// bars-gated auto-merge → refresh the checkout mirrors when the merge
/// was performed → reserve the next digest-bound approval and enqueue
/// the next eligible slice. A publication failure stops before the merge;
/// a hold, skip, or park stops before the mirror refresh; a refresh
/// failure stops before the plan advance.
pub async fn autonomous_delivery_transition<
    Publish,
    PublishFuture,
    Merge,
    MergeFuture,
    Refresh,
    RefreshFuture,
    Advance,
    AdvanceFuture,
>(
    publication_needed: bool,
    publish: Publish,
    merge: Merge,
    refresh: Refresh,
    advance: Advance,
) -> AutonomousDeliveryOutcome
where
    Publish: FnOnce() -> PublishFuture,
    PublishFuture: Future<Output = Result<(), String>>,
    Merge: FnOnce() -> MergeFuture,
    MergeFuture: Future<Output = AutoMergeTakeOutcome>,
    Refresh: FnOnce(String) -> RefreshFuture,
    RefreshFuture: Future<Output = Result<(), String>>,
    Advance: FnOnce() -> AdvanceFuture,
    AdvanceFuture: Future<Output = Result<autonomy::PlanAdvance, String>>,
{
    let published = if publication_needed {
        if let Err(detail) = publish().await {
            return AutonomousDeliveryOutcome::PublicationFailed { detail };
        }
        true
    } else {
        false
    };
    match merge().await {
        AutoMergeTakeOutcome::Merged { merge_commit, .. } => {
            if let Err(detail) = refresh(merge_commit.clone()).await {
                return AutonomousDeliveryOutcome::MirrorRefreshFailed { detail };
            }
            match advance().await {
                Ok(advance) => AutonomousDeliveryOutcome::Merged {
                    merge_commit,
                    published,
                    advance,
                },
                Err(detail) => AutonomousDeliveryOutcome::PlanAdvanceFailed { detail },
            }
        }
        AutoMergeTakeOutcome::HeldForHuman { verdict_digest } => {
            AutonomousDeliveryOutcome::HeldForHuman { verdict_digest }
        }
        AutoMergeTakeOutcome::Skipped(reason) => AutonomousDeliveryOutcome::MergeSkipped(reason),
        AutoMergeTakeOutcome::Parked { detail } => {
            AutonomousDeliveryOutcome::MergeParked { detail }
        }
    }
}

/// Refreshes every local checkout mirror under `checkout_root` to the
/// merged head: each child directory that is a git clone (has `.git`)
/// fetches the merged commit from the local publication repository and
/// checks it out detached, force-updating the working tree. Non-git
/// children are left untouched. Failures name the path, operation, and
/// commit so a failed refresh is actionable and never silent.
///
/// # Errors
///
/// The checkout root is not a directory, the head is not a 40-hex sha, or
/// any mirror's fetch/checkout fails.
pub fn refresh_checkout_mirrors(
    checkout_root: &Path,
    publish_repository: &Path,
    merged_head: &str,
) -> Result<(), String> {
    if !checkout_root.is_dir() {
        return Err(format!(
            "checkout-mirror refresh failed: {} is not a directory",
            checkout_root.display()
        ));
    }
    if merged_head.len() != 40 || !merged_head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!(
            "checkout-mirror refresh failed: `{merged_head}` is not a 40-hex commit sha"
        ));
    }
    let publish = publish_repository
        .to_str()
        .ok_or_else(|| {
            format!(
                "checkout-mirror refresh failed: publication repository path {} is not UTF-8",
                publish_repository.display()
            )
        })?
        .to_owned();
    let entries = std::fs::read_dir(checkout_root).map_err(|error| {
        format!(
            "checkout-mirror refresh failed: cannot read checkout root {}: {error}",
            checkout_root.display()
        )
    })?;
    for entry in entries {
        let path = entry
            .map_err(|error| {
                format!(
                    "checkout-mirror refresh failed: cannot read an entry under {}: {error}",
                    checkout_root.display()
                )
            })?
            .path();
        if !path.is_dir() || !path.join(".git").exists() {
            continue;
        }
        let fetch = mirror_git(
            &path,
            "fetch the merged head",
            &["fetch", "--quiet", &publish, merged_head],
        )?;
        if !fetch.status.success() {
            return Err(format!(
                "checkout-mirror refresh failed: `git fetch {publish} {merged_head}` in {} \
                 exited with {}: {}",
                path.display(),
                fetch.status,
                String::from_utf8_lossy(&fetch.stderr).trim()
            ));
        }
        let checkout = mirror_git(
            &path,
            "check out the merged head",
            &["checkout", "--detach", "--force", merged_head],
        )?;
        if !checkout.status.success() {
            return Err(format!(
                "checkout-mirror refresh failed: `git checkout --detach --force {merged_head}` \
                 in {} exited with {}: {}",
                path.display(),
                checkout.status,
                String::from_utf8_lossy(&checkout.stderr).trim()
            ));
        }
    }
    Ok(())
}

fn mirror_git(path: &Path, operation: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .map_err(|error| {
            format!(
                "checkout-mirror refresh failed: could not invoke git to {operation} in {}: \
                 {error}",
                path.display()
            )
        })
}

/// Whether the publication ledger already records a publication for the
/// execution. Queried directly from `publication_records`, matching the
/// orchestration crate's existing direct read that keeps the crate
/// dependency direction intact.
async fn publication_recorded(pool: &sqlx::PgPool, request_id: Uuid) -> Result<bool, String> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT result_tree_digest FROM publication_records WHERE request_id = $1::uuid",
    )
    .bind(request_id.to_string())
    .fetch_optional(pool)
    .await
    .map_err(|error| format!("publication ledger read failed: {error}"))?;
    Ok(row.is_some())
}

/// Resolves the planning request an execution belongs to from the
/// dispatch-visibility row written at submission.
///
/// `Ok(None)` means only that no dispatch row exists (older fixtures), in
/// which case no plan advance is attempted. A database error or a
/// malformed id is an `Err` so the caller fails closed instead of
/// silently skipping the plan advance.
async fn planning_request_id_for_execution(
    pool: &sqlx::PgPool,
    request_id: Uuid,
) -> Result<Option<Uuid>, String> {
    let row = sqlx::query_as::<_, (String,)>(
        "SELECT planning_request_id::text FROM execution_dispatches WHERE request_id = $1::uuid",
    )
    .bind(request_id.to_string())
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        format!("planning-request lookup failed for execution {request_id}: {error}")
    })?;
    planning_request_id_from_row(request_id, row)
}

/// Classifies the dispatch-row lookup result: an absent row is the legacy
/// no-plan case, a present row must carry a valid planning request id,
/// and anything else is an error rather than an absent plan.
fn planning_request_id_from_row(
    request_id: Uuid,
    row: Option<(String,)>,
) -> Result<Option<Uuid>, String> {
    let Some((id,)) = row else {
        return Ok(None);
    };
    Uuid::parse_str(&id).map(Some).map_err(|error| {
        format!(
            "planning-request lookup for execution {request_id} returned an invalid \
             planning_request_id `{id}`: {error}"
        )
    })
}

/// After an execution run converges, run the autonomous delivery
/// transition when the local publication target is configured: publish
/// locally when the ledger has no record, auto-merge, refresh checkout
/// mirrors after a performed merge, and only then advance the plan. A
/// deterministic failure (or exhausted transient retries), a refused
/// publication, or a failed mirror refresh records once and parks the run
/// row; a hold stays terminal and is never bypassed.
async fn auto_merge_after_execution(
    env: &EngineEnv,
    run_state: &RunStateStore,
    planning_request_id: Option<Uuid>,
    request_id: Uuid,
    base: DriveOutcome,
) -> Result<DriveOutcome, String> {
    let Some(publish_repository) = env.runtime.local_publish_repository.as_deref() else {
        return Ok(base);
    };
    let url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let pool = sqlx::PgPool::connect(&url)
        .await
        .map_err(|error| format!("evidence database connect failed: {error}"))?;
    let publication_needed = match publication_recorded(&pool, request_id).await {
        Ok(recorded) => !recorded,
        Err(detail) => {
            let outcome = park_after_delivery_failure(
                &pool,
                env,
                request_id,
                "execution-publish-parked",
                detail,
            )
            .await;
            pool.close().await;
            return Ok(outcome);
        }
    };
    let planning_id = match planning_request_id {
        Some(id) => Some(id),
        None => match planning_request_id_for_execution(&pool, request_id).await {
            Ok(id) => id,
            Err(detail) => {
                let outcome = park_after_delivery_failure(
                    &pool,
                    env,
                    request_id,
                    "execution-advance-parked",
                    detail,
                )
                .await;
                pool.close().await;
                return Ok(outcome);
            }
        },
    };
    let root = env.runtime.repository_root.clone();
    let checkout_root = env.runtime.checkout_root.clone();
    let publish_path = publish_repository.to_path_buf();
    let now = chrono::Utc::now();
    let outcome = {
        let publish_pool = pool.clone();
        let publish_root = root.clone();
        let publish_path = publish_path.clone();
        let merge_pool = pool.clone();
        let merge_root = root.clone();
        let merge_path = publish_path.clone();
        let advance_pool = pool.clone();
        let advance_root = root.clone();
        let advance_state = run_state.clone();
        let refresh_path = publish_path.clone();
        autonomous_delivery_transition(
            publication_needed,
            move || async move {
                let _gate = engine_merge_gate().await;
                delivery::publish_execution(&publish_pool, &publish_root, &publish_path, request_id)
                    .await
                    .map(|_| ())
            },
            move || async move {
                auto_merge_take(&merge_pool, &merge_root, &merge_path, request_id, now).await
            },
            move |merge_commit| async move {
                refresh_checkout_mirrors(&checkout_root, &refresh_path, &merge_commit)
            },
            move || async move {
                match planning_id {
                    Some(planning) => {
                        autonomy::advance_plan_after_merge(
                            &advance_pool,
                            &advance_root,
                            planning,
                            &advance_state,
                        )
                        .await
                    }
                    None => Ok(autonomy::PlanAdvance::NotApplicable),
                }
            },
        )
        .await
    };
    let parked = match outcome {
        AutonomousDeliveryOutcome::Merged {
            merge_commit,
            published,
            advance,
        } => {
            eprintln!(
                "engine: execution {request_id} {} as {merge_commit} ({advance:?})",
                if published {
                    "published and auto-merged"
                } else {
                    "auto-merged"
                }
            );
            None
        }
        AutonomousDeliveryOutcome::HeldForHuman { verdict_digest } => {
            eprintln!(
                "engine: merge of execution {request_id} held for a human \
                 (verdict {verdict_digest}); no slice was advanced"
            );
            None
        }
        AutonomousDeliveryOutcome::MergeSkipped(reason) => {
            eprintln!(
                "engine: auto-merge of execution {request_id} skipped ({}); no slice was advanced",
                reason.as_str()
            );
            None
        }
        AutonomousDeliveryOutcome::MergeParked { detail } => Some(DriveOutcome::Parked {
            step: "execution-merge-parked".to_owned(),
            reason: detail,
        }),
        AutonomousDeliveryOutcome::PublicationFailed { detail } => Some(
            park_after_delivery_failure(&pool, env, request_id, "execution-publish-parked", detail)
                .await,
        ),
        AutonomousDeliveryOutcome::MirrorRefreshFailed { detail } => Some(
            park_after_delivery_failure(
                &pool,
                env,
                request_id,
                "execution-mirror-refresh-parked",
                detail,
            )
            .await,
        ),
        AutonomousDeliveryOutcome::PlanAdvanceFailed { detail } => Some(DriveOutcome::Parked {
            step: "execution-advance-parked".to_owned(),
            reason: detail,
        }),
    };
    pool.close().await;
    Ok(parked.unwrap_or(base))
}

/// Records one delivery failure on the take's evidence chain (idempotent
/// against existing terminal merge evidence) and returns the parked
/// outcome so the resume loop never retries it blindly.
async fn park_after_delivery_failure(
    pool: &sqlx::PgPool,
    env: &EngineEnv,
    request_id: Uuid,
    step: &str,
    detail: String,
) -> DriveOutcome {
    let detail = match record_merge_failure(
        pool,
        &env.runtime.repository_root,
        request_id,
        &detail,
        chrono::Utc::now(),
    )
    .await
    {
        Ok(_) => detail,
        Err(error) => format!("{detail}; recording the failure also failed: {error}"),
    };
    DriveOutcome::Parked {
        step: step.to_owned(),
        reason: detail,
    }
}

/// MAMBO-5-03 (gap #75): the plan-convergence autonomy hook, shared by the
/// plan and plan-resume drives. A pending terminal gets the risk-tiers.v0
/// plan-approval decision applied server-side; an auto-approved dispatch is
/// enqueued as an execution run under its deterministic request id (the
/// exactly-once key), a T3 or already-advanced plan parks awaiting the
/// human whose verdict path enqueues the follow-up.
async fn drive_plan_convergence(
    env: &EngineEnv,
    run_state: &RunStateStore,
    envelope: &contracts::EvidenceEnvelope,
) -> Result<DriveOutcome, String> {
    if envelope.outcome.status != contracts::OutcomeStatus::Pending {
        return Ok(DriveOutcome::terminal(format!(
            "plan-{}",
            envelope.outcome.status.as_str()
        )));
    }
    let planning_id = envelope.request_id.to_string();
    let dispatch =
        autonomy::drive_pending_terminal(&env.runtime.repository_root, &planning_id).await?;
    match dispatch {
        Some(request) => {
            let key = request.request_id.to_string();
            let payload = serde_json::to_value(&request)
                .map_err(|error| format!("execution request is not serializable: {error}"))?;
            run_state
                .enqueue(&key, WorkflowKind::Execution, &payload)
                .await
                .map_err(|error| error.to_string())?;
            Ok(DriveOutcome::terminal(format!(
                "execution-dispatched:{key}"
            )))
        }
        None => Ok(DriveOutcome::awaiting_human("plan-pending")),
    }
}

/// Drives one plan run to its terminal — the `PlanWorkflow` handler body
/// with the journal removed: the machine re-derives every step and B1
/// completion reuse replays already-paid stages instead of re-buying them.
async fn drive_plan(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: DurablePlanRequest = serde_json::from_value(payload)
        .map_err(|error| format!("plan payload did not deserialize: {error}"))?;
    let mut machine = if let Some(basis) = request.revision.clone() {
        let facts =
            plan_resume::plan_revision_facts_from_env(request.request, &basis, &env.runtime)
                .await?;
        PlanningMachine::resume(facts.request, &env.runtime, facts.seed)
            .map_err(|error| error.to_string())?
    } else {
        PlanningMachine::new(request.request, &env.runtime).map_err(|error| error.to_string())?
    };
    while let Some(stage_request) = machine.stage_request() {
        let response = crate::execute_landed_stage(stage_request, env.store.clone()).await;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_envelope(&envelope).map_err(|error| error.to_string())?;
    append_evidence(&bytes, false).await?;
    drive_plan_convergence(env, run_state, &envelope).await
}

/// Drives one plan-resume run (gap #74) — the `PlanResumeWorkflow` body:
/// facts re-assemble deterministically from durable evidence and CAS
/// content, the resumed machine drives the standard stages, and the
/// terminal appends under latest-record idempotency.
async fn drive_plan_resume(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: plan_resume::PlanResumeRequest = serde_json::from_value(payload)
        .map_err(|error| format!("plan-resume payload did not deserialize: {error}"))?;
    let facts = plan_resume::plan_resume_facts_from_env(&request, &env.runtime).await?;
    let mut machine = PlanningMachine::resume(facts.request, &env.runtime, facts.seed)
        .map_err(|error| error.to_string())?;
    while let Some(stage_request) = machine.stage_request() {
        let response = crate::execute_landed_stage(stage_request, env.store.clone()).await;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_envelope(&envelope).map_err(|error| error.to_string())?;
    append_evidence(&bytes, true).await?;
    drive_plan_convergence(env, run_state, &envelope).await
}

/// Drives one program (PRD) run — the `ProgramWorkflow` body.
async fn drive_program(
    env: &EngineEnv,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: DurableProgramRequest = serde_json::from_value(payload)
        .map_err(|error| format!("program payload did not deserialize: {error}"))?;
    let mut machine =
        ProgramMachine::new(request.request, &env.runtime).map_err(|error| error.to_string())?;
    while let Some(stage_request) = machine.stage_request() {
        let response = crate::execute_landed_program_stage(stage_request, env.store.clone()).await;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_program_envelope(&envelope).map_err(|error| error.to_string())?;
    append_evidence(&bytes, true).await?;
    Ok(DriveOutcome::terminal(format!(
        "program-{}",
        envelope.outcome.status.as_str()
    )))
}

/// Drives one decomposition run — the `ProgramDecompositionWorkflow` body.
async fn drive_program_decomposition(
    env: &EngineEnv,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: crate::DurableDecompositionRequest = serde_json::from_value(payload)
        .map_err(|error| format!("decomposition payload did not deserialize: {error}"))?;
    let mode = request.request.mode;
    let mut machine = DecompositionMachine::new(request.request, &env.runtime)
        .map_err(|error| error.to_string())?;
    while let Some(stage_request) = machine.stage_request() {
        let response =
            crate::execute_landed_decomposition_stage(stage_request, env.store.clone()).await?;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_decomposition_envelope_for_mode(&envelope, mode)
        .map_err(|error| error.to_string())?;
    append_evidence(&bytes, true).await?;
    Ok(DriveOutcome::terminal(format!(
        "decomposition-{}",
        envelope.outcome.status.as_str()
    )))
}

/// Drives one execution run — the `ExecutionWorkflow` body. Safe to
/// replay: approval consumption, operation rows, claims, and the terminal
/// append are all idempotent under the durable request identity.
async fn drive_execution_run(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: execution::ExecutionRequest = serde_json::from_value(payload)
        .map_err(|error| format!("execution payload did not deserialize: {error}"))?;
    let request_id = request.request_id;
    let planning_request_id = request.planning_request_id;
    let response =
        execution::wiring::drive_execution(&request, env.telemetry.as_ref().as_ref()).await?;
    let outcome = execution_outcome(&response);
    if response.status == "converged" {
        auto_merge_after_execution(
            env,
            run_state,
            Some(planning_request_id),
            request_id,
            outcome,
        )
        .await
    } else {
        Ok(outcome)
    }
}

/// Drives one execution-resume run — the `ExecutionResumeWorkflow` body,
/// selecting the same three resume flavors by the same request flags.
async fn drive_execution_resume_run(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: execution::resume::ExecutionResumeRequest = serde_json::from_value(payload)
        .map_err(|error| format!("execution-resume payload did not deserialize: {error}"))?;
    let request_id = request.request_id;
    let telemetry = env.telemetry.as_ref().as_ref();
    let response = if request.granted_review_budget {
        execution::wiring::drive_review_budget_resume(&request, telemetry).await?
    } else if request.granted_review_loops.is_some() {
        execution::wiring::drive_fix_resume(&request, telemetry).await?
    } else {
        execution::wiring::drive_test_resume(&request, telemetry).await?
    };
    let outcome = execution_outcome(&response);
    if response.status == "converged" {
        auto_merge_after_execution(env, run_state, None, request_id, outcome).await
    } else {
        Ok(outcome)
    }
}

/// An escalated execution parks awaiting the human verdict whose accept
/// enqueues the resume run; everything else is terminal.
fn execution_outcome(response: &execution::wiring::ExecutionDispatchResponse) -> DriveOutcome {
    let step = format!("execution-{}", response.status);
    if response.status == "escalated" {
        DriveOutcome::awaiting_human(step)
    } else {
        DriveOutcome::terminal(step)
    }
}

/// Takes ONE dispatch derivation step — the `ProgramDispatchWorkflow` body
/// with the journal and the in-handler sleep removed: the resume loop's
/// poll interval is the re-derivation cadence, and every step is a fresh
/// derivation from durable evidence (the driver keeps no queue of its
/// own). Member submissions enqueue under their deterministic request ids,
/// so a repeated derivation attaches instead of double-dispatching.
async fn drive_program_dispatch(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: ProgramDispatchWorkflowRequest = serde_json::from_value(payload)
        .map_err(|error| format!("program-dispatch payload did not deserialize: {error}"))?;
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let step = program_dispatch::driver::dispatch_once(
        &writer_url,
        &env.runtime.artifact_database_url,
        request.program_id,
        Some(&env.runtime.repository_root),
        env.runtime.local_publish_repository.as_deref(),
    )
    .await?;
    if let Some(submission) = step.submission {
        let key = submission.request.request.id.to_string();
        let payload = serde_json::to_value(&submission)
            .map_err(|error| format!("plan submission is not serializable: {error}"))?;
        run_state
            .enqueue(&key, WorkflowKind::Plan, &payload)
            .await
            .map_err(|error| error.to_string())?;
    }
    if let Some(request) = step.execution_submission {
        let key = request.request_id.to_string();
        let payload = serde_json::to_value(&request)
            .map_err(|error| format!("execution submission is not serializable: {error}"))?;
        run_state
            .enqueue(&key, WorkflowKind::Execution, &payload)
            .await
            .map_err(|error| error.to_string())?;
    }
    if step.state.is_terminal() {
        Ok(DriveOutcome::terminal(format!(
            "dispatch-{}",
            step.state.as_str()
        )))
    } else {
        Ok(DriveOutcome::InProgress {
            step: format!("dispatch-{}", step.state.as_str()),
        })
    }
}

/// One derivation step over one run row, routed by workflow kind. Every
/// error is a retry: effects are idempotent (re-entry is safe), and the
/// attempt budget parks persistent failures for an operator.
pub async fn drive(env: &EngineEnv, run_state: &RunStateStore, row: &RunRow) -> DriveOutcome {
    let payload = row.payload.clone();
    let result = match row.workflow {
        WorkflowKind::Plan => drive_plan(env, run_state, payload).await,
        WorkflowKind::PlanResume => drive_plan_resume(env, run_state, payload).await,
        WorkflowKind::Program => drive_program(env, payload).await,
        WorkflowKind::ProgramDecomposition => drive_program_decomposition(env, payload).await,
        WorkflowKind::ProgramDispatch => drive_program_dispatch(env, run_state, payload).await,
        WorkflowKind::Execution => drive_execution_run(env, run_state, payload).await,
        WorkflowKind::ExecutionResume => drive_execution_resume_run(env, run_state, payload).await,
    };
    match result {
        Ok(outcome) => outcome,
        Err(error) => DriveOutcome::retry(error),
    }
}

/// Applies a drive outcome to the run row — strictly AFTER the durable
/// writes the drive performed (the crash-safety ordering: a crash before
/// this update leaves the row in flight and the next pass re-enters).
async fn apply_outcome(
    run_state: &RunStateStore,
    row: &RunRow,
    outcome: DriveOutcome,
    park_after: i32,
) -> Result<(), String> {
    match outcome {
        DriveOutcome::Done { status, step } => run_state
            .complete(&row.run_key, status, &step)
            .await
            .map_err(|error| error.to_string()),
        DriveOutcome::InProgress { step } => run_state
            .progress(&row.run_key, &step)
            .await
            .map_err(|error| error.to_string()),
        DriveOutcome::Retry { error } => {
            eprintln!(
                "engine: run {} ({}) derivation failed (attempt {}): {error}",
                row.run_key,
                row.workflow.as_str(),
                row.attempts + 1
            );
            run_state
                .record_failure(&row.run_key, &error, park_after)
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        }
        DriveOutcome::Parked { step, reason } => {
            eprintln!("engine: run {} parked at {step}: {reason}", row.run_key);
            run_state
                .park(&row.run_key, &step, &reason)
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        }
    }
}

/// One pass of the resume loop over an injected driver — the testable
/// core (N1 fault injection drives this with scripted derivations): scan
/// the in-flight rows, take one derivation step each, and advance each row
/// only after its drive completed. Returns how many rows were driven.
///
/// A shutdown request (gap #108) is honored strictly BETWEEN rows: the
/// row being driven always finishes its drive AND its row update before
/// the request is observed, so a graceful stop can never orphan completed
/// stage work behind a stale `dispatched` operation or in-flight row.
/// Rows not yet started are left untouched for the next boot's startup
/// pass.
///
/// # Errors
///
/// The in-flight scan or a row update failing (drive failures are
/// recorded on the row, never returned).
pub async fn run_once_guarded_with<F, Fut>(
    run_state: &RunStateStore,
    park_after: i32,
    shutdown: &tokio::sync::watch::Receiver<bool>,
    driver: F,
) -> Result<usize, String>
where
    F: Fn(RunRow) -> Fut,
    Fut: Future<Output = DriveOutcome>,
{
    let rows = run_state
        .in_flight(SCAN_LIMIT)
        .await
        .map_err(|error| error.to_string())?;
    let mut driven = 0;
    for row in rows {
        if *shutdown.borrow() {
            break;
        }
        let outcome = driver(row.clone()).await;
        apply_outcome(run_state, &row, outcome, park_after).await?;
        driven += 1;
    }
    Ok(driven)
}

/// [`run_once_guarded_with`] without a shutdown request: every scanned
/// row is driven.
///
/// # Errors
///
/// The in-flight scan or a row update failing (drive failures are
/// recorded on the row, never returned).
pub async fn run_once_with<F, Fut>(
    run_state: &RunStateStore,
    park_after: i32,
    driver: F,
) -> Result<usize, String>
where
    F: Fn(RunRow) -> Fut,
    Fut: Future<Output = DriveOutcome>,
{
    let (_tx, rx) = tokio::sync::watch::channel(false);
    run_once_guarded_with(run_state, park_after, &rx, driver).await
}

/// One production pass: every in-flight run takes one derivation step
/// against the real collaborators.
///
/// # Errors
///
/// The in-flight scan or a row update failing.
pub async fn run_once(
    env: &EngineEnv,
    run_state: &RunStateStore,
    park_after: i32,
) -> Result<usize, String> {
    run_once_with(run_state, park_after, |row| async move {
        drive(env, run_state, &row).await
    })
    .await
}

/// Default and hard-capped worker concurrency for [`run_loop`]. Mirrors
/// `program_dispatch`'s `MAMBO_PROGRAM_MAX_CONCURRENCY` knob so enqueued
/// parallel DAG lanes actually execute concurrently rather than serially.
const DEFAULT_ENGINE_MAX_CONCURRENCY: usize = 2;
const HARD_CAP_ENGINE_MAX_CONCURRENCY: usize = 4;

fn engine_max_concurrency() -> usize {
    std::env::var("MAMBO_PROGRAM_MAX_CONCURRENCY")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map(|n| n.clamp(1, HARD_CAP_ENGINE_MAX_CONCURRENCY))
        .unwrap_or(DEFAULT_ENGINE_MAX_CONCURRENCY)
}

/// Bounded-concurrency worker loop driving up to `max_concurrency` distinct
/// in-flight `run_state` rows concurrently via a `tokio::task::JoinSet`.
///
/// SIGTERM/SIGINT (via `shutdown`) stops spawning new rows, drains every
/// currently running task and persists its outcome, then returns cleanly.
pub async fn run_loop_concurrent_with<F, Fut>(
    run_state: &RunStateStore,
    poll_interval: Duration,
    park_after: i32,
    max_concurrency: usize,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    driver: F,
) where
    F: Fn(RunRow) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = DriveOutcome> + Send + 'static,
{
    let max_concurrency = max_concurrency.max(1);
    let driver = Arc::new(driver);
    let mut join_set: tokio::task::JoinSet<(RunRow, DriveOutcome)> = tokio::task::JoinSet::new();
    let mut active_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    loop {
        while let Some(joined) = join_set.try_join_next() {
            match joined {
                Ok((row, outcome)) => {
                    active_keys.remove(&row.run_key);
                    if let Err(error) = apply_outcome(run_state, &row, outcome, park_after).await {
                        eprintln!("engine: apply_outcome failed for {}: {error}", row.run_key);
                    }
                }
                Err(error) => eprintln!("engine: worker task panicked: {error}"),
            }
        }

        if *shutdown.borrow() {
            while let Some(joined) = join_set.join_next().await {
                match joined {
                    Ok((row, outcome)) => {
                        active_keys.remove(&row.run_key);
                        if let Err(error) =
                            apply_outcome(run_state, &row, outcome, park_after).await
                        {
                            eprintln!("engine: apply_outcome failed for {}: {error}", row.run_key);
                        }
                    }
                    Err(error) => eprintln!("engine: worker task panicked: {error}"),
                }
            }
            println!("engine: graceful stop — remaining rows resume on next boot");
            return;
        }

        if active_keys.len() < max_concurrency {
            match run_state.in_flight(SCAN_LIMIT).await {
                Ok(rows) => {
                    let mut spawned = 0usize;
                    for row in rows {
                        if active_keys.len() >= max_concurrency || *shutdown.borrow() {
                            break;
                        }
                        if !active_keys.insert(row.run_key.clone()) {
                            continue;
                        }
                        let driver = Arc::clone(&driver);
                        join_set.spawn(async move {
                            let outcome = driver(row.clone()).await;
                            (row, outcome)
                        });
                        spawned += 1;
                    }
                    if spawned > 0 {
                        println!(
                            "engine: spawned {spawned} in-flight run(s) ({}/{max_concurrency} active)",
                            active_keys.len()
                        );
                    }
                }
                Err(error) => eprintln!("engine: in-flight scan failed: {error}"),
            }
        }

        if join_set.is_empty() {
            tokio::select! {
                () = tokio::time::sleep(poll_interval) => {}
                _ = shutdown.changed() => {}
            }
        } else {
            tokio::select! {
                Some(joined) = join_set.join_next() => {
                    match joined {
                        Ok((row, outcome)) => {
                            active_keys.remove(&row.run_key);
                            if let Err(error) = apply_outcome(run_state, &row, outcome, park_after).await {
                                eprintln!("engine: apply_outcome failed for {}: {error}", row.run_key);
                            }
                        }
                        Err(error) => eprintln!("engine: worker task panicked: {error}"),
                    }
                }
                () = tokio::time::sleep(poll_interval) => {}
                _ = shutdown.changed() => {}
            }
        }
    }
}

/// The resume loop: an immediate startup pass (N1 — in-flight work found
/// on boot is re-entered without waiting), then continuous bounded-concurrent
/// execution (up to `MAMBO_PROGRAM_MAX_CONCURRENCY`, default 2, cap 4).
///
/// SIGTERM/SIGINT request a graceful stop (gap #108): every row currently
/// being driven finishes its drive and its row update, remaining rows are
/// left for the next boot, and the loop exits cleanly.
pub async fn run_loop(
    env: &EngineEnv,
    run_state: &RunStateStore,
    poll_interval: Duration,
    park_after: i32,
) {
    let (shutdown_tx, shutdown) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut sigterm), Ok(mut sigint)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            eprintln!("engine: signal handler setup failed; graceful stop unavailable");
            return;
        };
        tokio::select! {
            _ = sigterm.recv() => {}
            _ = sigint.recv() => {}
        }
        println!("engine: shutdown requested — finishing active row(s), then stopping");
        let _ = shutdown_tx.send(true);
    });
    let max_concurrency = engine_max_concurrency();
    println!("engine: worker concurrency set to {max_concurrency}");
    let env_owned = env.clone();
    let run_state_owned = run_state.clone();
    run_loop_concurrent_with(
        run_state,
        poll_interval,
        park_after,
        max_concurrency,
        shutdown,
        move |row| {
            let env = env_owned.clone();
            let run_state = run_state_owned.clone();
            async move { drive(&env, &run_state, &row).await }
        },
    )
    .await;
}

/// Boots the resume loop from the environment: trusted runtime config,
/// one artifact pool, the run-state store over the factory writer
/// database, optional telemetry, and the single-engine advisory lock held
/// on a dedicated connection for the process lifetime.
///
/// # Errors
///
/// Missing configuration, unreachable databases, or another engine
/// already holding the lock.
pub async fn run_from_env() -> Result<(), String> {
    let runtime = TrustedRuntimeConfig::from_env().map_err(|error| error.to_string())?;
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let telemetry = Arc::new(crate::telemetry_from_env()?);
    // One engine per factory: the advisory lock lives on this dedicated
    // connection; losing the connection releases the lock.
    use sqlx::Connection as _;
    let mut lock_connection = sqlx::PgConnection::connect(&writer_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    if !run_state::try_engine_lock(&mut lock_connection)
        .await
        .map_err(|error| error.to_string())?
    {
        return Err("another resume loop already holds the engine lock".to_owned());
    }
    let pool = sqlx::PgPool::connect(&writer_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    let artifact_pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let env = EngineEnv {
        runtime,
        store: ArtifactStore::new(artifact_pool),
        telemetry,
    };
    let run_state = RunStateStore::Postgres(pool);
    let poll_interval = Duration::from_secs(
        std::env::var("MAMBO_ENGINE_POLL_SECONDS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_POLL_SECONDS),
    );
    let park_after = std::env::var("MAMBO_ENGINE_MAX_ATTEMPTS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_PARK_AFTER_ATTEMPTS);
    println!(
        "engine: resume loop up (poll {}s, park after {} attempts)",
        poll_interval.as_secs(),
        park_after
    );
    run_loop(&env, &run_state, poll_interval, park_after).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use run_state::MemoryRuns;
    use serde_json::json;
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    fn memory() -> RunStateStore {
        RunStateStore::Memory(MemoryRuns::default())
    }

    /// A deterministic two-step workflow fixture with B1-style completion
    /// reuse: each step's durable side effect is recorded exactly once
    /// under its completion key; a re-entered step recalls the recorded
    /// completion instead of re-executing — the planning_ops
    /// `CompletionKey` discipline in miniature.
    #[derive(Clone, Default)]
    struct DurableLedger {
        /// Completion store: (run_key, step) → recorded completion.
        completions: Arc<Mutex<BTreeMap<(String, String), String>>>,
        /// Every PAID side effect, in order (what must never duplicate).
        side_effects: Arc<Mutex<Vec<String>>>,
    }

    impl DurableLedger {
        /// Executes one step idempotently: a recorded completion replays
        /// free; a fresh step pays its side effect and records it.
        fn step(&self, run_key: &str, step: &str) -> String {
            let key = (run_key.to_owned(), step.to_owned());
            let mut completions = self.completions.lock().unwrap();
            if let Some(recorded) = completions.get(&key) {
                return recorded.clone();
            }
            let effect = format!("{run_key}:{step}");
            self.side_effects.lock().unwrap().push(effect.clone());
            completions.insert(key, effect.clone());
            effect
        }

        fn side_effects(&self) -> Vec<String> {
            self.side_effects.lock().unwrap().clone()
        }
    }

    /// The scripted drive: stage then terminal-append, both through the
    /// idempotent ledger — the same derive-from-durable-records shape the
    /// production drives have.
    fn scripted_drive(ledger: &DurableLedger, row: &RunRow) -> DriveOutcome {
        ledger.step(&row.run_key, "stage:product");
        let terminal = ledger.step(&row.run_key, "terminal-append");
        DriveOutcome::terminal(format!("accepted:{terminal}"))
    }

    /// N1 fault injection (ADR-0014 §S2 cutover criterion): a crash
    /// mid-run — AFTER the durable stage and terminal writes, BEFORE the
    /// run-state row advanced — leaves an in-flight row with persisted
    /// durable records. The restarted loop's single pass re-enters the
    /// run, completion reuse replays the already-paid steps without
    /// duplicating any side effect, and the row converges to terminal.
    #[tokio::test]
    async fn crash_mid_run_reenters_and_converges_without_duplicate_side_effects() {
        let run_state = memory();
        let ledger = DurableLedger::default();
        run_state
            .enqueue(
                "01900000-plan",
                WorkflowKind::Plan,
                &json!({"fixture": true}),
            )
            .await
            .unwrap();

        // First attempt: the drive performs its durable writes, then the
        // process crashes before the row update (we simulate the crash by
        // never applying an outcome — exactly the state a kill -9 leaves).
        let row = run_state.in_flight(10).await.unwrap().remove(0);
        let crashed = scripted_drive(&ledger, &row);
        assert!(matches!(crashed, DriveOutcome::Done { .. }));
        assert_eq!(
            ledger.side_effects(),
            vec![
                "01900000-plan:stage:product",
                "01900000-plan:terminal-append"
            ],
            "the crashed attempt paid each durable effect exactly once"
        );
        let stale = run_state.find("01900000-plan").await.unwrap().unwrap();
        assert_eq!(
            stale.status,
            RunStatus::InFlight,
            "the crash left a stale in-flight row — the safe re-entry state"
        );

        // Restart: one pass of the resume loop re-enters the run.
        let driven = run_once_with(&run_state, 3, |row| {
            let ledger = ledger.clone();
            async move { scripted_drive(&ledger, &row) }
        })
        .await
        .unwrap();
        assert_eq!(driven, 1, "the startup scan re-entered the stale run");

        // Convergence: no duplicated side effects (completion reuse made
        // the re-entry free) and the row is terminal.
        assert_eq!(
            ledger.side_effects(),
            vec![
                "01900000-plan:stage:product",
                "01900000-plan:terminal-append"
            ],
            "re-entry reused recorded completions instead of re-paying"
        );
        let converged = run_state.find("01900000-plan").await.unwrap().unwrap();
        assert_eq!(converged.status, RunStatus::Terminal);
        assert_eq!(converged.step, "accepted:01900000-plan:terminal-append");

        // Idle loop: nothing left in flight.
        let driven = run_once_with(&run_state, 3, |row| {
            let ledger = ledger.clone();
            async move { scripted_drive(&ledger, &row) }
        })
        .await
        .unwrap();
        assert_eq!(driven, 0);
    }

    /// Gap #108: a shutdown request is honored strictly between rows —
    /// the row whose drive raised it still gets its row update (no
    /// orphaned completed work), and rows not yet started stay in flight
    /// untouched for the next boot's startup pass.
    #[tokio::test]
    async fn shutdown_finishes_the_current_row_and_leaves_the_rest_for_next_boot() {
        let run_state = memory();
        run_state
            .enqueue("run-a", WorkflowKind::Plan, &json!({}))
            .await
            .unwrap();
        run_state
            .enqueue("run-b", WorkflowKind::Plan, &json!({}))
            .await
            .unwrap();

        // SIGTERM arrives while run-a is mid-drive: run-a still completes
        // (drive AND row update), run-b is never started.
        let (shutdown_tx, shutdown) = tokio::sync::watch::channel(false);
        let shutdown_tx = Arc::new(shutdown_tx);
        let driven = run_once_guarded_with(&run_state, 3, &shutdown, |row| {
            let shutdown_tx = Arc::clone(&shutdown_tx);
            async move {
                let _ = shutdown_tx.send(true);
                DriveOutcome::terminal(format!("done:{}", row.run_key))
            }
        })
        .await
        .unwrap();
        assert_eq!(
            driven, 1,
            "the in-progress row finished; no new row started"
        );
        let finished = run_state.find("run-a").await.unwrap().unwrap();
        assert_eq!(finished.status, RunStatus::Terminal);
        let untouched = run_state.find("run-b").await.unwrap().unwrap();
        assert_eq!(
            untouched.status,
            RunStatus::InFlight,
            "the unstarted row is left for the next boot"
        );

        // A pre-signalled shutdown drives nothing at all.
        let driven = run_once_guarded_with(&run_state, 3, &shutdown, |row| async move {
            DriveOutcome::terminal(format!("done:{}", row.run_key))
        })
        .await
        .unwrap();
        assert_eq!(driven, 0);
        let untouched = run_state.find("run-b").await.unwrap().unwrap();
        assert_eq!(untouched.status, RunStatus::InFlight);
    }

    /// A failing derivation stays in flight (retried next pass) until the
    /// attempt budget parks it for an operator — never silently dropped.
    #[tokio::test]
    async fn persistent_failures_retry_then_park_at_the_attempt_budget() {
        let run_state = memory();
        run_state
            .enqueue("bad-run", WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        run_once_with(&run_state, 2, |_| async {
            DriveOutcome::retry("collaborator down")
        })
        .await
        .unwrap();
        let row = run_state.find("bad-run").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::InFlight, "first failure retries");
        assert_eq!(row.attempts, 1);
        assert_eq!(row.last_error.as_deref(), Some("collaborator down"));
        run_once_with(&run_state, 2, |_| async {
            DriveOutcome::retry("collaborator still down")
        })
        .await
        .unwrap();
        let row = run_state.find("bad-run").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::Parked, "budget exhaustion parks");
        assert!(run_state.in_flight(10).await.unwrap().is_empty());
    }

    /// A non-terminal dispatch derivation keeps the row in flight with a
    /// fresh step marker (the loop is the poll cadence), and a terminal
    /// one completes it — the `ProgramDispatchWorkflow` loop flattened
    /// onto the resume loop.
    #[tokio::test]
    async fn dispatch_progress_stays_in_flight_until_terminal() {
        let run_state = memory();
        run_state
            .enqueue("prog-1", WorkflowKind::ProgramDispatch, &json!({}))
            .await
            .unwrap();
        run_once_with(&run_state, 3, |_| async {
            DriveOutcome::InProgress {
                step: "dispatch-await".to_owned(),
            }
        })
        .await
        .unwrap();
        let row = run_state.find("prog-1").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::InFlight);
        assert_eq!(row.step, "dispatch-await");
        run_once_with(&run_state, 3, |_| async {
            DriveOutcome::terminal("dispatch-complete")
        })
        .await
        .unwrap();
        let row = run_state.find("prog-1").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::Terminal);
        assert_eq!(row.step, "dispatch-complete");
    }

    /// An escalated run parks awaiting the human whose verdict enqueues
    /// the follow-up resume run — the loop never spins on it.
    #[tokio::test]
    async fn escalations_await_a_human_instead_of_respinning() {
        let run_state = memory();
        run_state
            .enqueue("exec-1", WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        run_once_with(&run_state, 3, |_| async {
            DriveOutcome::awaiting_human("execution-escalated")
        })
        .await
        .unwrap();
        let row = run_state.find("exec-1").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::AwaitingHuman);
        assert!(run_state.in_flight(10).await.unwrap().is_empty());
    }

    /// The execution outcome mapping mirrors the dispatch response
    /// statuses the Restate workflows returned.
    #[test]
    fn execution_outcomes_map_escalations_to_awaiting_human() {
        let response = |status: &str| execution::wiring::ExecutionDispatchResponse {
            status: status.to_owned(),
            envelope: json!({}),
            evidence_seq: 1,
            evidence_hash: "sha256:00".to_owned(),
        };
        assert_eq!(
            execution_outcome(&response("converged")),
            DriveOutcome::terminal("execution-converged")
        );
        assert_eq!(
            execution_outcome(&response("escalated")),
            DriveOutcome::awaiting_human("execution-escalated")
        );
        assert_eq!(
            execution_outcome(&response("refused")),
            DriveOutcome::terminal("execution-refused")
        );
    }

    #[tokio::test]
    async fn run_loop_drives_independent_rows_concurrently() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let run_state = RunStateStore::Memory(MemoryRuns::default());
        run_state
            .enqueue("row-1", run_state::WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        run_state
            .enqueue("row-2", run_state::WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();

        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(AtomicUsize::new(0));
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        let a = Arc::clone(&active);
        let p = Arc::clone(&peak);
        let d = Arc::clone(&done);
        let tx = shutdown_tx.clone();
        run_loop_concurrent_with(
            &run_state,
            Duration::from_millis(10),
            5,
            2,
            shutdown_rx,
            move |_row| {
                let a = Arc::clone(&a);
                let p = Arc::clone(&p);
                let d = Arc::clone(&d);
                let tx = tx.clone();
                async move {
                    let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                    p.fetch_max(cur, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    a.fetch_sub(1, Ordering::SeqCst);
                    if d.fetch_add(1, Ordering::SeqCst) + 1 >= 2 {
                        let _ = tx.send(true);
                    }
                    DriveOutcome::terminal("done")
                }
            },
        )
        .await;

        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert!(run_state.in_flight(10).await.unwrap().is_empty());
    }
    /// Concurrent merge attempts that write local `refs/heads/main` are
    /// serialized by the single engine-wide gate against a real local bare
    /// repository: no two attempts overlap and every published file lands
    /// on main.
    #[tokio::test]
    async fn concurrent_merge_attempts_serialize_through_the_engine_gate_against_a_bare_repo() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        fn run_git(dir: &Path, args: &[&str]) -> String {
            let output = std::process::Command::new("git")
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
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        }

        fn run_bare_git(bare: &Path, args: &[&str]) -> String {
            let output = std::process::Command::new("git")
                .arg("--git-dir")
                .arg(bare)
                .args(args)
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_AUTHOR_NAME", "test")
                .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
                .env("GIT_COMMITTER_NAME", "test")
                .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
                .output()
                .expect("spawn bare git");
            assert!(
                output.status.success(),
                "git --git-dir {bare:?} {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        }

        let temp = tempfile::tempdir().expect("tempdir");
        let bare = temp.path().join("target.git");
        run_git(
            temp.path(),
            &["init", "-q", "--bare", bare.to_str().unwrap()],
        );
        let seed = temp.path().join("seed");
        std::fs::create_dir_all(&seed).expect("seed dir");
        run_git(&seed, &["init", "-q"]);
        std::fs::write(seed.join("README.md"), "# seed\n").expect("write");
        run_git(&seed, &["add", "-A"]);
        run_git(&seed, &["commit", "-q", "-m", "seed"]);
        run_git(
            &seed,
            &["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"],
        );
        let base = run_git(&seed, &["rev-parse", "HEAD"]);
        for index in 0..4 {
            let branch = format!("pub-{index}");
            run_git(&seed, &["checkout", "-q", "-b", &branch, &base]);
            std::fs::write(seed.join(format!("file-{index}.txt")), format!("{index}\n"))
                .expect("write file");
            run_git(&seed, &["add", "-A"]);
            run_git(&seed, &["commit", "-q", "-m", &format!("pub {index}")]);
            run_git(
                &seed,
                &[
                    "push",
                    "-q",
                    bare.to_str().unwrap(),
                    &format!("HEAD:refs/heads/{branch}"),
                ],
            );
        }

        let barrier = Arc::new(tokio::sync::Barrier::new(4));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for index in 0..4 {
            let barrier = Arc::clone(&barrier);
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            let bare = bare.clone();
            handles.push(tokio::spawn(async move {
                let branch = format!("pub-{index}");
                barrier.wait().await;
                let _gate = engine_merge_gate().await;
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(current, Ordering::SeqCst);
                let main = run_bare_git(&bare, &["rev-parse", "refs/heads/main"]);
                let output = run_bare_git(
                    &bare,
                    &[
                        "merge-tree",
                        "--write-tree",
                        &main,
                        &format!("refs/heads/{branch}"),
                    ],
                );
                let tree = output.lines().next().unwrap_or_default().to_owned();
                let commit = run_bare_git(
                    &bare,
                    &[
                        "commit-tree",
                        &tree,
                        "-p",
                        &main,
                        "-p",
                        &format!("refs/heads/{branch}"),
                        "-m",
                        &format!("merge {branch}"),
                    ],
                );
                run_bare_git(&bare, &["update-ref", "refs/heads/main", &commit]);
                tokio::time::sleep(Duration::from_millis(25)).await;
                active.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        for handle in handles {
            handle.await.expect("merge attempt task");
        }

        assert_eq!(
            peak.load(Ordering::SeqCst),
            1,
            "the engine gate must serialize every main-touching merge attempt"
        );
        let files = run_bare_git(&bare, &["ls-tree", "-r", "--name-only", "refs/heads/main"]);
        for index in 0..4 {
            assert!(
                files.contains(&format!("file-{index}.txt")),
                "published file-{index}.txt must land on main: {files}"
            );
        }
    }

    /// Deterministic merge failures record their park once and retry zero
    /// times.
    #[tokio::test]
    async fn deterministic_auto_merge_failure_parks_with_zero_retries() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let attempts = Arc::new(AtomicUsize::new(0));
        let sleeps = Arc::new(Mutex::new(Vec::<Duration>::new()));
        let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
        let attempts_c = Arc::clone(&attempts);
        let sleeps_c = Arc::clone(&sleeps);
        let recorded_c = Arc::clone(&recorded);
        let outcome = run_auto_merge_with_retry(
            move || {
                let attempts = Arc::clone(&attempts_c);
                async move {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    delivery::AutoMergeOutcome::DeterministicFailure {
                        detail: "git conflict".to_owned(),
                    }
                }
            },
            move |duration| {
                sleeps_c.lock().unwrap().push(duration);
                async {}
            },
            move |detail| {
                recorded_c.lock().unwrap().push(detail.to_owned());
                async { Ok::<(), String>(()) }
            },
            2,
            Duration::from_secs(2),
        )
        .await;

        assert_eq!(
            outcome,
            AutoMergeTakeOutcome::Parked {
                detail: "git conflict".to_owned()
            }
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(sleeps.lock().unwrap().is_empty());
        assert_eq!(recorded.lock().unwrap().as_slice(), ["git conflict"]);
    }

    /// Transient merge failures retry at most twice with the fixed
    /// two-second backoff, recording nothing until exhaustion, then record
    /// exactly once and park.
    #[tokio::test]
    async fn transient_auto_merge_failure_retries_twice_then_parks_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let attempts = Arc::new(AtomicUsize::new(0));
        let sleeps = Arc::new(Mutex::new(Vec::<Duration>::new()));
        let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
        let attempts_c = Arc::clone(&attempts);
        let sleeps_c = Arc::clone(&sleeps);
        let recorded_c = Arc::clone(&recorded);
        let outcome = run_auto_merge_with_retry(
            move || {
                let attempts = Arc::clone(&attempts_c);
                async move {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    delivery::AutoMergeOutcome::TransientFailure {
                        detail: "git push lock timed out".to_owned(),
                    }
                }
            },
            move |duration| {
                sleeps_c.lock().unwrap().push(duration);
                async {}
            },
            move |detail| {
                recorded_c.lock().unwrap().push(detail.to_owned());
                async { Ok::<(), String>(()) }
            },
            2,
            Duration::from_secs(2),
        )
        .await;

        assert_eq!(
            outcome,
            AutoMergeTakeOutcome::Parked {
                detail: "git push lock timed out".to_owned()
            }
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 3, "initial + two retries");
        assert_eq!(
            sleeps.lock().unwrap().as_slice(),
            [Duration::from_secs(2), Duration::from_secs(2)]
        );
        assert_eq!(
            recorded.lock().unwrap().as_slice(),
            ["git push lock timed out"],
            "the terminal record is written exactly once, after exhaustion"
        );
    }

    /// A transient failure that clears on retry succeeds without ever
    /// recording a terminal failure.
    #[tokio::test]
    async fn transient_auto_merge_retry_recovers_without_terminal_recording() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let attempts = Arc::new(AtomicUsize::new(0));
        let sleeps = Arc::new(Mutex::new(Vec::<Duration>::new()));
        let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
        let attempts_c = Arc::clone(&attempts);
        let sleeps_c = Arc::clone(&sleeps);
        let recorded_c = Arc::clone(&recorded);
        let outcome = run_auto_merge_with_retry(
            move || {
                let attempts = Arc::clone(&attempts_c);
                async move {
                    let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                    if attempt < 2 {
                        delivery::AutoMergeOutcome::TransientFailure {
                            detail: "connection reset".to_owned(),
                        }
                    } else {
                        delivery::AutoMergeOutcome::Merged {
                            merge_commit: "cafebabe".to_owned(),
                            sampled: true,
                        }
                    }
                }
            },
            move |duration| {
                sleeps_c.lock().unwrap().push(duration);
                async {}
            },
            move |detail| {
                recorded_c.lock().unwrap().push(detail.to_owned());
                async { Ok::<(), String>(()) }
            },
            2,
            Duration::from_secs(2),
        )
        .await;

        assert_eq!(
            outcome,
            AutoMergeTakeOutcome::Merged {
                merge_commit: "cafebabe".to_owned(),
                sampled: true
            }
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
        assert_eq!(
            sleeps.lock().unwrap().as_slice(),
            [Duration::from_secs(2), Duration::from_secs(2)]
        );
        assert!(recorded.lock().unwrap().is_empty());
    }

    /// A hold-for-human outcome is returned untouched: no retry, no sleep,
    /// and no failure record, so it can never be converted into an
    /// automatic merge.
    #[tokio::test]
    async fn hold_for_human_verdict_is_never_bypassed_or_retried() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let attempts = Arc::new(AtomicUsize::new(0));
        let sleeps = Arc::new(Mutex::new(Vec::<Duration>::new()));
        let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
        let attempts_c = Arc::clone(&attempts);
        let sleeps_c = Arc::clone(&sleeps);
        let recorded_c = Arc::clone(&recorded);
        let outcome = run_auto_merge_with_retry(
            move || {
                let attempts = Arc::clone(&attempts_c);
                async move {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    delivery::AutoMergeOutcome::HeldForHuman {
                        verdict_digest: "sha256:held".to_owned(),
                    }
                }
            },
            move |duration| {
                sleeps_c.lock().unwrap().push(duration);
                async {}
            },
            move |detail| {
                recorded_c.lock().unwrap().push(detail.to_owned());
                async { Ok::<(), String>(()) }
            },
            2,
            Duration::from_secs(2),
        )
        .await;

        assert_eq!(
            outcome,
            AutoMergeTakeOutcome::HeldForHuman {
                verdict_digest: "sha256:held".to_owned()
            }
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(sleeps.lock().unwrap().is_empty());
        assert!(recorded.lock().unwrap().is_empty());
    }

    /// A MergeReport holding for a human maps to HeldForHuman, never to a
    /// merge, even when the report carries no execution refusal.
    #[test]
    fn hold_for_human_merge_report_maps_to_held_not_merged() {
        let request_id = Uuid::now_v7();
        let mut verdict = delivery::MergeVerdict {
            request_id,
            workflow: delivery::WorkflowType::ExecutionLoop.as_str().to_owned(),
            decision: delivery::MergeDecision::HoldForHuman,
            declared_tier: contracts::RiskTier::T0,
            actual_tier: contracts::RiskTier::T0,
            effective_tier: contracts::RiskTier::T0,
            declared_autonomy: delivery::Autonomy::Mandatory,
            effective_autonomy: delivery::Autonomy::Mandatory,
            satisfied: Vec::new(),
            unmet: Vec::new(),
            reasons: vec!["bars hold".to_owned()],
            sampled: false,
            promotion_eligible: false,
            bars_version: "merge-bars.v1".to_owned(),
            bars_digest: format!("sha256:{}", "a".repeat(64)),
            verdict_digest: String::new(),
        };
        verdict.verdict_digest = verdict.recomputed_digest();
        let digest = verdict.verdict_digest.clone();
        let report = delivery::MergeReport {
            verdict,
            verdict_seq: 1,
            merged: None,
            merge_seq: None,
            track_record: delivery::TrackRecord::empty(),
            execution_refusal: None,
        };
        assert_eq!(
            delivery::auto_merge_outcome_from_report(report),
            delivery::AutoMergeOutcome::HeldForHuman {
                verdict_digest: digest
            }
        );
    }

    /// With `MAMBO_LOCAL_PUBLISH_REPO` unconfigured, the execution-converged
    /// hook performs no merge attempt and preserves the terminal outcome.
    #[tokio::test]
    async fn execution_auto_merge_skips_without_a_configured_local_publish_repo() {
        let pool =
            sqlx::PgPool::connect_lazy("postgres://unused@127.0.0.1:1/unused").expect("lazy pool");
        let env = EngineEnv {
            runtime: TrustedRuntimeConfig {
                checkout_root: std::path::PathBuf::from("."),
                repository_root: std::path::PathBuf::from("."),
                contract_root: std::path::PathBuf::from("."),
                artifact_database_url: "postgres://unused".to_owned(),
                local_publish_repository: None,
            },
            store: ArtifactStore::new(pool),
            telemetry: Arc::new(None),
        };
        let run_state = memory();
        let base = DriveOutcome::terminal("execution-converged");
        let outcome =
            auto_merge_after_execution(&env, &run_state, None, Uuid::now_v7(), base.clone())
                .await
                .expect("unconfigured delivery is a clean no-op");
        assert_eq!(outcome, base);
    }

    /// A planning-request lookup error is returned as an error, never the
    /// `None` sentinel that means "no dispatch row exists": conflating the
    /// two would silently skip the plan advance after a delivery.
    #[tokio::test]
    async fn planning_request_lookup_failure_is_not_an_absent_plan() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(250))
            .connect_lazy("postgres://unused@127.0.0.1:1/unused")
            .expect("lazy pool");
        let error = planning_request_id_for_execution(&pool, Uuid::now_v7())
            .await
            .expect_err("an unreachable database must fail the lookup, not report absence");
        assert!(
            error.contains("planning-request lookup failed"),
            "the error names the failed lookup: {error}"
        );
    }

    /// The lookup classifies its row: absent is the legacy no-op, a valid
    /// id resolves, and a malformed id fails closed instead of degrading
    /// to `PlanAdvance::NotApplicable`.
    #[test]
    fn planning_request_row_distinguishes_absence_from_a_malformed_id() {
        let request_id = Uuid::now_v7();
        assert_eq!(
            planning_request_id_from_row(request_id, None).expect("absent row is the legacy no-op"),
            None
        );
        let planning_request_id = Uuid::now_v7();
        assert_eq!(
            planning_request_id_from_row(request_id, Some((planning_request_id.to_string(),)))
                .expect("a valid row resolves"),
            Some(planning_request_id)
        );
        let error = planning_request_id_from_row(request_id, Some(("not-a-uuid".to_owned(),)))
            .expect_err("a malformed planning id must not degrade to an absent plan");
        assert!(error.contains("invalid planning_request_id"), "{error}");
    }

    /// The parked-failure record is a schema-valid v2 evidence record that
    /// reads back as terminal hold-for-human evidence (so repeated sweeps
    /// skip it) and names the auto-merge failure explicitly.
    #[test]
    fn auto_merge_failure_record_is_valid_terminal_evidence() {
        let request_id = Uuid::now_v7();
        let terminal = contracts::EvidenceEnvelopeV2 {
            schema_version: contracts::EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
            request_id,
            request_type: contracts::EvidenceRequestTypeV1::Execute,
            provenance: contracts::Provenance {
                workflow_version: "test".to_owned(),
                policy_version: "test".to_owned(),
                skill_versions: None,
                context_sources: None,
                target_refs: None,
            },
            stages: Vec::new(),
            compensations: None,
            checks: None,
            policy: contracts::PolicyRecord {
                risk_tier: contracts::RiskTier::T0,
                tier_raised: None,
                decisions: Vec::new(),
                exceptions: None,
            },
            economics: contracts::Economics {
                model_cost_usd: 0.0,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization: 0.0,
            },
            decisions: None,
            approvals: None,
            consumptions: None,
            pull_request: None,
            release: None,
            outcome: contracts::EvidenceOutcomeV2 {
                status: contracts::OutcomeStatus::Accepted,
                acceptance_basis: Some(vec![contracts::AcceptanceBasis::MergedUnmodified]),
                measures: None,
                escalation: None,
                disposition: None,
            },
        };
        let envelope =
            auto_merge_failure_envelope(&terminal, None, "git merge conflict", chrono::Utc::now());
        let measures = envelope.outcome.measures.clone().unwrap_or_default();
        assert!(
            measures.contains(&"merge.failure=auto-merge".to_owned()),
            "failure marker missing from measures: {measures:?}"
        );
        let bytes = serde_json::to_vec(&envelope).expect("serialize failure envelope");
        evidence::validate_declared(&bytes).expect("failure record validates as v2 evidence");
        let record = evidence::EvidenceRecord {
            seq: 2,
            request_id: request_id.to_string(),
            prev_record_hash: "0".repeat(64),
            record_hash: "1".repeat(64),
            envelope: bytes,
        };
        assert_eq!(
            delivery::terminal_merge_evidence(&[record]),
            Some(delivery::TerminalMergeEvidence::HeldForHuman)
        );
    }
}
