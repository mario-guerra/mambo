//! The merge engine: the one place the pure evaluator is wired to the
//! durable world.
//!
//! The engine reads (evidence chain, publication ledger, target
//! repository), computes a verdict with [`crate::evaluator::evaluate`],
//! records the verdict *before* acting, and only then — if the verdict
//! says so — merges. It composes the landed publication machinery rather
//! than reimplementing any of it: publication admission, scanners, branch
//! creation, and the publication ledger all stay in `crates/gh`, and the
//! engine consumes what they produced.
//!
//! Everything that can refuse, refuses before the repository is touched.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use contracts::{EvidenceEnvelopeV2, RiskTier, SamplingVerdict};
use evidence::{ChainVerification, EvidenceRecord, EvidenceStore};
use gh::gitwork;
use gh::persistence::{PublicationLedger, PublicationRecord};
use gh::publish::{LOCAL_BOT_EMAIL, LOCAL_BOT_NAME, publication_branch};
use sqlx::PgPool;
use uuid::Uuid;

use crate::bars::{MergeBars, WorkflowType};
use crate::evaluator::{MergeDecision, MergeInputs, MergeVerdict, evaluate};
use crate::ratchet::{MergeObservation, TrackRecord};
use crate::record::{self, MergeFacts};
use crate::revert::{self, RevertOutcome};
use crate::tier;

/// The gate a refused merge execution escalates at.
pub const EXECUTION_GATE: &str = "merge-execution";

/// Why the engine could not reach a verdict or could not act on one.
///
/// Note what is *not* here: "the verdict said hold". A hold is a
/// successful outcome of the engine, recorded in the chain and surfaced
/// in the escalation queue — not an error.
#[derive(Debug)]
pub enum EngineError {
    /// A prerequisite refused before anything was read or written.
    Refused(String),
    /// Infrastructure failed.
    Failed(String),
    /// The request has no evidence at all.
    NotFound(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(detail) => write!(formatter, "merge refused: {detail}"),
            Self::Failed(detail) => write!(formatter, "merge failed: {detail}"),
            Self::NotFound(detail) => write!(formatter, "merge refused: {detail}"),
        }
    }
}

impl std::error::Error for EngineError {}

fn refused(detail: impl Into<String>) -> EngineError {
    EngineError::Refused(detail.into())
}

fn failed(detail: impl Into<String>) -> EngineError {
    EngineError::Failed(detail.into())
}

/// What one `mambo merge` run produced.
#[derive(Debug, Clone)]
pub struct MergeReport {
    /// The verdict, exactly as recorded.
    pub verdict: MergeVerdict,
    /// The chain sequence of the verdict record.
    pub verdict_seq: i64,
    /// What the merge did, when it merged.
    pub merged: Option<MergeFacts>,
    /// The chain sequence of the merge record, when it merged.
    pub merge_seq: Option<i64>,
    /// The track record the verdict was computed against.
    pub track_record: TrackRecord,
    /// A refusal that happened *after* the verdict was recorded — a
    /// stale base, for instance. The verdict stands; the merge did not
    /// happen and the request is parked.
    pub execution_refusal: Option<String>,
}

/// The durable handles the engine needs.
pub struct Engine {
    pool: PgPool,
    evidence: EvidenceStore,
    publications: PublicationLedger,
    root: PathBuf,
    repository: PathBuf,
    bars: MergeBars,
    allow_disjoint_base_drift: bool,
}

/// The facts read out of the target repository for one request.
struct TargetFacts {
    target_head: String,
    publication_head: String,
    pinned_base: String,
    changed_paths: Vec<String>,
}

impl Engine {
    /// Builds an engine over a writer pool, the factory's own checkout
    /// (from which `.lockedfiles` and the bar file are read), and the
    /// local publication target.
    ///
    /// # Errors
    /// Returns [`EngineError::Refused`] when the bar file cannot be
    /// loaded; an unloadable bar grants nothing.
    pub fn new(pool: PgPool, root: &Path, repository: &Path) -> Result<Self, EngineError> {
        let bars = MergeBars::load_from_root(root).map_err(|error| refused(error.to_string()))?;
        Ok(Self {
            pool: pool.clone(),
            evidence: EvidenceStore::new(pool.clone()),
            publications: PublicationLedger::new(pool),
            root: root.to_path_buf(),
            repository: repository.to_path_buf(),
            bars,
            allow_disjoint_base_drift: false,
        })
    }

    /// Enables serial merge-queue advancement when the target branch has
    /// advanced past `pinned_base` exclusively on paths disjoint from the
    /// publication's delta (still fails closed on any overlap, non-ancestor
    /// history rewrite, or post-merge tree mismatch).
    #[must_use]
    pub const fn with_disjoint_merge_queue(mut self, enabled: bool) -> Self {
        self.allow_disjoint_base_drift = enabled;
        self
    }

    /// The loaded bar.
    #[must_use]
    pub fn bars(&self) -> &MergeBars {
        &self.bars
    }

    /// Whether the serial disjoint merge queue is enabled on this engine.
    #[must_use]
    pub const fn disjoint_merge_queue(&self) -> bool {
        self.allow_disjoint_base_drift
    }

    /// Every merge observation the chain holds, for ratchet reporting.
    ///
    /// # Errors
    /// Returns [`EngineError::Failed`] when the chain cannot be read.
    pub async fn observations(&self) -> Result<Vec<MergeObservation>, EngineError> {
        let records = self.all_records().await?;
        Ok(record::observations(&record::scan_events(&records)))
    }

    async fn all_records(&self) -> Result<Vec<EvidenceRecord>, EngineError> {
        let head = self
            .evidence
            .head()
            .await
            .map_err(|error| failed(error.to_string()))?;
        let mut records = Vec::new();
        for seq in 1..=head.last_seq {
            let record = self
                .evidence
                .get_by_seq(seq)
                .await
                .map_err(|error| failed(error.to_string()))?
                .ok_or_else(|| failed(format!("evidence seq {seq} is missing from the chain")))?;
            records.push(record);
        }
        Ok(records)
    }

    /// Evaluates a request and acts on the verdict.
    ///
    /// Ordering is the whole safety argument: the chain is verified, the
    /// verdict is computed from recorded evidence, the verdict is
    /// appended, and only then is a repository touched. A crash anywhere
    /// after the verdict append leaves a recorded decision with no merge
    /// — visible, re-runnable, and never a merge nobody decided.
    ///
    /// # Errors
    /// Returns [`EngineError`] when a prerequisite refuses or
    /// infrastructure fails. A `hold-for-human` verdict is a success.
    pub async fn decide(
        &self,
        request_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<MergeReport, EngineError> {
        let decided = self.evaluate(request_id, now).await?;
        self.act(decided, now).await
    }

    /// Computes the verdict without recording or acting on it — the
    /// `--dry-run` path, and the path the tests use to assert
    /// determinism.
    ///
    /// # Errors
    /// As [`Engine::decide`].
    pub async fn evaluate(
        &self,
        request_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Decided, EngineError> {
        // 1. The chain is either trustworthy or it is not. Verification
        //    happens before anything is read from it.
        let chain_verified = match evidence::verify_chain(&self.pool)
            .await
            .map_err(|error| failed(format!("evidence chain verification failed: {error}")))?
        {
            ChainVerification::Clean { .. } => true,
            ChainVerification::Broken(_) => false,
        };

        let records = self
            .evidence
            .get_by_request_id(&request_id.to_string())
            .await
            .map_err(|error| failed(error.to_string()))?;
        if records.is_empty() {
            return Err(EngineError::NotFound(format!(
                "no evidence recorded for request {request_id}"
            )));
        }
        let terminal =
            record::terminal_execute_envelope(request_id, &records).ok_or_else(|| {
                refused(format!(
                    "request {request_id} has no declared-v2 terminal execute envelope; only \
                 published execution results are merge candidates"
                ))
            })?;

        // 2. The publication the merge consumes. The engine never
        //    publishes; it merges what publication produced.
        let publication = self
            .publications
            .get(request_id)
            .await
            .map_err(|error| failed(error.to_string()))?
            .ok_or_else(|| {
                refused(format!(
                    "request {request_id} has no publication record; publish before merging"
                ))
            })?;
        let bound_tree = consistency::execution::terminal_result_tree(&terminal);
        let publication_digest_agreement =
            bound_tree.as_deref() == Some(publication.result_tree_digest.as_str());

        // 3. What the merge would actually change.
        let target = self.target_facts(&publication)?;
        let actual = tier::classify_actual(
            &publication.branch,
            &format!("refs/heads/{}", self.bars.target_branch()),
            &target.changed_paths,
            &self.root,
        )
        .map_err(|error| refused(error.to_string()))?;
        let declared_tier = terminal.policy.risk_tier;
        let path_agreement = tier::rank(actual.tier) <= tier::rank(declared_tier);

        // 4. The track record and the sampling position, derived fresh
        //    from the chain on every evaluation.
        let all = self.all_records().await?;
        let observations = record::observations(&record::scan_events(&all));
        let effective_tier = tier::higher(declared_tier, actual.tier);
        let track_record = TrackRecord::derive(
            &observations,
            WorkflowType::ExecutionLoop,
            effective_tier,
            now,
        );
        let sampling =
            record::sampling_position(&observations, WorkflowType::ExecutionLoop, effective_tier);

        // 5. Reversibility, proven rather than asserted.
        let revert_readiness = revert::self_check();

        let facts = record::evidence_facts(
            &terminal,
            chain_verified,
            publication_digest_agreement,
            path_agreement,
        );
        let verdict = evaluate(&MergeInputs {
            request_id,
            workflow: WorkflowType::ExecutionLoop,
            declared_tier,
            actual_tier: actual.tier,
            bars: &self.bars,
            facts: &facts,
            track_record: &track_record,
            revert_readiness: &revert_readiness,
            sampling,
        });

        Ok(Decided {
            request_id,
            terminal,
            publication,
            verdict,
            track_record,
            target_head: target.target_head,
            publication_head: target.publication_head,
            pinned_base: target.pinned_base,
            changed_paths: target.changed_paths,
            ci_green: facts.test_stage_pass,
            result_tree_digest: bound_tree.unwrap_or_default(),
        })
    }

    fn target_facts(&self, publication: &PublicationRecord) -> Result<TargetFacts, EngineError> {
        let remote = self.repository.to_string_lossy().into_owned();
        let work = tempfile::tempdir().map_err(|error| failed(error.to_string()))?;
        gitwork::init_repo(work.path()).map_err(|error| failed(error.to_string()))?;
        gitwork::fetch(
            work.path(),
            &remote,
            &format!("refs/heads/{}", self.bars.target_branch()),
            None,
        )
        .map_err(|error| {
            refused(format!(
                "target branch {} is not fetchable from {remote}: {error}",
                self.bars.target_branch()
            ))
        })?;
        let target_head = gitwork::rev_parse(work.path(), "FETCH_HEAD")
            .map_err(|error| failed(error.to_string()))?;
        // The publication *branch*, not the pinned sha: the recorded
        // head must still be what the branch points at. A branch that
        // has moved since publication is a different result, and the
        // engine refuses rather than merging the ledger's memory of it.
        let branch = publication_branch(publication.request_id);
        gitwork::fetch(work.path(), &remote, &format!("refs/heads/{branch}"), None).map_err(
            |error| {
                refused(format!(
                    "publication branch {branch} is not fetchable from {remote}: {error}"
                ))
            },
        )?;
        let publication_head = gitwork::rev_parse(work.path(), "FETCH_HEAD")
            .map_err(|error| failed(error.to_string()))?;
        if publication_head != publication.head_sha {
            return Err(refused(format!(
                "publication branch {branch} is at {publication_head}, but the publication                  ledger recorded {}; republish before merging",
                publication.head_sha
            )));
        }
        let pinned_base = gitwork::rev_parse(work.path(), &format!("{publication_head}^1"))
            .map_err(|error| {
                refused(format!(
                    "publication head {publication_head} has no parent commit: {error}"
                ))
            })?;
        let changed_paths = gitwork::changed_paths(work.path(), &pinned_base, &publication_head)
            .map_err(|error| failed(error.to_string()))?;
        Ok(TargetFacts {
            target_head,
            publication_head,
            pinned_base,
            changed_paths,
        })
    }

    /// Records the verdict and, when it merges, performs the merge.
    ///
    /// # Errors
    /// Returns [`EngineError`] when the chain append or the git work
    /// fails.
    pub async fn act(
        &self,
        decided: Decided,
        now: DateTime<Utc>,
    ) -> Result<MergeReport, EngineError> {
        let verdict_envelope = record::verdict_envelope(&decided.terminal, &decided.verdict, now);
        let (verdict_seq, _) = self.append(&verdict_envelope).await?;

        if !decided.verdict.decision.merges() {
            return Ok(MergeReport {
                verdict: decided.verdict,
                verdict_seq,
                merged: None,
                merge_seq: None,
                track_record: decided.track_record,
                execution_refusal: None,
            });
        }

        // The verdict was computed from evidence; the merge needs one
        // more fact that only the target can answer: is the base the
        // publication was built on still the head? If not, the published
        // tree is not the tree merging would produce, so the engine
        // refuses rather than inventing a resolution — unless the
        // operator already merged the publication through the documented
        // normal git workflow, in which case the engine adopts and
        // records that merge instead of denying it happened.
        if decided.pinned_base != decided.target_head {
            if let Some(facts) = self.adopt_operator_merge(&decided)? {
                let mut verdict = decided.verdict.clone();
                verdict.reasons.push(format!(
                    "merge.adopted-operator-merge:{}",
                    facts.merge_commit
                ));
                let merge_envelope = record::merge_envelope(
                    &decided.terminal,
                    &verdict,
                    &facts,
                    decided.ci_green,
                    now,
                );
                let (merge_seq, _) = self.append(&merge_envelope).await?;
                return Ok(MergeReport {
                    verdict,
                    verdict_seq,
                    merged: Some(facts),
                    merge_seq: Some(merge_seq),
                    track_record: decided.track_record,
                    execution_refusal: None,
                });
            }
            if self.allow_disjoint_base_drift
                && let Some(facts) = self.perform_disjoint_merge(&decided, now)?
            {
                let mut verdict = decided.verdict.clone();
                verdict.reasons.push(format!(
                    "merge.disjoint-base-merge:{}..{}",
                    decided.pinned_base, decided.target_head
                ));
                let merge_envelope = record::merge_envelope(
                    &decided.terminal,
                    &verdict,
                    &facts,
                    decided.ci_green,
                    now,
                );
                let (merge_seq, _) = self.append(&merge_envelope).await?;
                return Ok(MergeReport {
                    verdict,
                    verdict_seq,
                    merged: Some(facts),
                    merge_seq: Some(merge_seq),
                    track_record: decided.track_record,
                    execution_refusal: None,
                });
            }
            let detail = format!(
                "publication {} was built on base {}, but {} is now at {}; republish against the \
                 current head",
                decided.publication_head,
                decided.pinned_base,
                self.bars.target_branch(),
                decided.target_head
            );
            let refusal = record::verdict_envelope(
                &decided.terminal,
                &parked(&decided.verdict, &format!("merge.base-drift:{detail}")),
                now,
            );
            self.append(&refusal).await?;
            return Ok(MergeReport {
                verdict: decided.verdict,
                verdict_seq,
                merged: None,
                merge_seq: None,
                track_record: decided.track_record,
                execution_refusal: Some(detail),
            });
        }

        let facts = self.perform_merge(&decided, now)?;
        let merge_envelope = record::merge_envelope(
            &decided.terminal,
            &decided.verdict,
            &facts,
            decided.ci_green,
            now,
        );
        let (merge_seq, _) = self.append(&merge_envelope).await?;
        Ok(MergeReport {
            verdict: decided.verdict,
            verdict_seq,
            merged: Some(facts),
            merge_seq: Some(merge_seq),
            track_record: decided.track_record,
            execution_refusal: None,
        })
    }

    fn perform_merge(
        &self,
        decided: &Decided,
        now: DateTime<Utc>,
    ) -> Result<MergeFacts, EngineError> {
        let remote = self.repository.to_string_lossy().into_owned();
        let branch = self.bars.target_branch().to_owned();
        let work = tempfile::tempdir().map_err(|error| failed(error.to_string()))?;
        gitwork::init_repo(work.path()).map_err(|error| failed(error.to_string()))?;
        gitwork::fetch(work.path(), &remote, &format!("refs/heads/{branch}"), None)
            .map_err(|error| failed(error.to_string()))?;
        let publication = publication_branch(decided.request_id);
        gitwork::fetch(
            work.path(),
            &remote,
            &format!("refs/heads/{publication}"),
            None,
        )
        .map_err(|error| failed(error.to_string()))?;
        let message = format!(
            "Merge publication for request {} ({})\n\nResult tree: {}\nVerdict: {}\nBars: {}",
            decided.request_id,
            publication,
            decided.result_tree_digest,
            decided.verdict.verdict_digest,
            decided.verdict.bars_digest,
        );
        let timestamp = format!("{} +0000", now.timestamp());
        let merge = gitwork::merge_commit(
            work.path(),
            &decided.target_head,
            &decided.publication_head,
            LOCAL_BOT_NAME,
            LOCAL_BOT_EMAIL,
            &message,
            &timestamp,
        )
        .map_err(|error| failed(error.to_string()))?;
        let merged_tree =
            gitwork::tree_of(work.path(), &merge).map_err(|error| failed(error.to_string()))?;
        let published_tree = gitwork::tree_of(work.path(), &decided.publication_head)
            .map_err(|error| failed(error.to_string()))?;
        if merged_tree != published_tree {
            return Err(failed(format!(
                "merge produced tree {merged_tree}, which is not the published tree \
                 {published_tree}"
            )));
        }
        gitwork::push_commit(work.path(), &remote, &merge, &branch, None)
            .map_err(|error| failed(error.to_string()))?;
        Ok(MergeFacts {
            merge_commit: merge,
            publication_head: decided.publication_head.clone(),
            target_branch: branch,
            target: decided.publication.target.as_str().to_owned(),
            merged_tree,
            result_tree_digest: decided.result_tree_digest.clone(),
            changed_paths: decided.changed_paths.clone(),
            redeploy_obligations: self.bars.redeploy_obligations(&decided.changed_paths),
        })
    }

    /// Serial merge-queue 3-way merge for bounded DAG concurrency: when
    /// `target_head` has advanced strictly forward from `pinned_base`
    /// (`is_ancestor`) and `changed_paths(pinned_base..target_head)` is
    /// completely disjoint from `decided.changed_paths`, performs a pure
    /// object-store 3-way merge (`git merge-tree --write-tree`), verifies
    /// every path from both sides is preserved verbatim in the resulting
    /// tree, and pushes the merge commit. Returns `Ok(None)` on any overlap
    /// or non-ancestor drift so the caller falls through to `merge.base-drift`.
    fn perform_disjoint_merge(
        &self,
        decided: &Decided,
        now: DateTime<Utc>,
    ) -> Result<Option<MergeFacts>, EngineError> {
        let remote = self.repository.to_string_lossy().into_owned();
        let branch = self.bars.target_branch().to_owned();
        let work = tempfile::tempdir().map_err(|error| failed(error.to_string()))?;
        gitwork::init_repo(work.path()).map_err(|error| failed(error.to_string()))?;
        gitwork::fetch(work.path(), &remote, &format!("refs/heads/{branch}"), None)
            .map_err(|error| failed(error.to_string()))?;
        let publication = publication_branch(decided.request_id);
        gitwork::fetch(
            work.path(),
            &remote,
            &format!("refs/heads/{publication}"),
            None,
        )
        .map_err(|error| failed(error.to_string()))?;

        if !gitwork::is_ancestor(work.path(), &decided.pinned_base, &decided.target_head)
            .map_err(|error| failed(error.to_string()))?
        {
            return Ok(None);
        }
        let drift_paths =
            gitwork::changed_paths(work.path(), &decided.pinned_base, &decided.target_head)
                .map_err(|error| failed(error.to_string()))?;
        if drift_paths.is_empty() || decided.changed_paths.is_empty() {
            return Ok(None);
        }
        let pub_set: std::collections::BTreeSet<&str> =
            decided.changed_paths.iter().map(String::as_str).collect();
        if drift_paths
            .iter()
            .any(|path| pub_set.contains(path.as_str()))
        {
            return Ok(None);
        }

        let message = format!(
            "Merge publication for request {} ({})\n\nResult tree: {}\nVerdict: {}\nBars: {}\nDisjoint base merge: {}..{}",
            decided.request_id,
            publication,
            decided.result_tree_digest,
            decided.verdict.verdict_digest,
            decided.verdict.bars_digest,
            decided.pinned_base,
            decided.target_head,
        );
        let timestamp = format!("{} +0000", now.timestamp());
        let merge = gitwork::three_way_merge_commit(
            work.path(),
            &decided.target_head,
            &decided.publication_head,
            LOCAL_BOT_NAME,
            LOCAL_BOT_EMAIL,
            &message,
            &timestamp,
        )
        .map_err(|error| failed(error.to_string()))?;

        for path in &decided.changed_paths {
            let published = gitwork::tree_entry(work.path(), &decided.publication_head, path)
                .map_err(|error| failed(error.to_string()))?;
            let landed = gitwork::tree_entry(work.path(), &merge, path)
                .map_err(|error| failed(error.to_string()))?;
            if published != landed {
                return Err(failed(format!(
                    "disjoint merge altered published path {path}: expected {published:?}, got {landed:?}"
                )));
            }
        }
        for path in &drift_paths {
            let drifted = gitwork::tree_entry(work.path(), &decided.target_head, path)
                .map_err(|error| failed(error.to_string()))?;
            let landed = gitwork::tree_entry(work.path(), &merge, path)
                .map_err(|error| failed(error.to_string()))?;
            if drifted != landed {
                return Err(failed(format!(
                    "disjoint merge altered drifted path {path}: expected {drifted:?}, got {landed:?}"
                )));
            }
        }

        let merged_tree =
            gitwork::tree_of(work.path(), &merge).map_err(|error| failed(error.to_string()))?;
        gitwork::push_commit(work.path(), &remote, &merge, &branch, None)
            .map_err(|error| failed(error.to_string()))?;
        Ok(Some(MergeFacts {
            merge_commit: merge,
            publication_head: decided.publication_head.clone(),
            target_branch: branch,
            target: decided.publication.target.as_str().to_owned(),
            merged_tree,
            result_tree_digest: decided.result_tree_digest.clone(),
            changed_paths: decided.changed_paths.clone(),
            redeploy_obligations: self.bars.redeploy_obligations(&decided.changed_paths),
        }))
    }

    /// Detects and verifies a merge the operator already performed
    /// through the documented normal git workflow, so the engine can
    /// record it instead of refusing on base drift.
    ///
    /// Adoption demands two facts of the target, both fail-closed:
    /// 1. the publication head is an ancestor of the target head (the
    ///    merge is in the target's history, not merely claimed), and
    /// 2. for every changed path of the publication delta, the target
    ///    head carries exactly the publication's content — except
    ///    submodule gitlink paths, which no validated archive can carry
    ///    and which stay operator-owned (see `remote_tree_gitlinks`).
    ///
    /// Returns `None` when the publication was simply never merged;
    /// refuses when it is in the history but its content was dropped or
    /// altered (an `-s ours`-shaped merge must never satisfy a
    /// dependency edge).
    fn adopt_operator_merge(&self, decided: &Decided) -> Result<Option<MergeFacts>, EngineError> {
        let remote = self.repository.to_string_lossy().into_owned();
        let branch = self.bars.target_branch().to_owned();
        let work = tempfile::tempdir().map_err(|error| failed(error.to_string()))?;
        gitwork::init_repo(work.path()).map_err(|error| failed(error.to_string()))?;
        gitwork::fetch(work.path(), &remote, &format!("refs/heads/{branch}"), None)
            .map_err(|error| failed(error.to_string()))?;
        let publication = publication_branch(decided.request_id);
        gitwork::fetch(
            work.path(),
            &remote,
            &format!("refs/heads/{publication}"),
            None,
        )
        .map_err(|error| failed(error.to_string()))?;
        if !gitwork::is_ancestor(work.path(), &decided.publication_head, &decided.target_head)
            .map_err(|error| failed(error.to_string()))?
        {
            return Ok(None);
        }
        for path in &decided.changed_paths {
            let published = gitwork::tree_entry(work.path(), &decided.publication_head, path)
                .map_err(|error| failed(error.to_string()))?;
            let target = gitwork::tree_entry(work.path(), &decided.target_head, path)
                .map_err(|error| failed(error.to_string()))?;
            let is_gitlink = |entry: &Option<(String, String, String)>| {
                entry.as_ref().is_some_and(|(_, kind, _)| kind == "commit")
            };
            if is_gitlink(&published) || is_gitlink(&target) {
                continue;
            }
            if published != target {
                return Err(refused(format!(
                    "publication {} is in the history of {branch}, but its content at {path:?} \
                     is not what {branch} carries; an operator merge that drops published \
                     content cannot be adopted",
                    decided.publication_head
                )));
            }
        }
        let merge_commit = gitwork::first_connecting_merge(
            work.path(),
            &decided.publication_head,
            &decided.target_head,
        )
        .map_err(|error| failed(error.to_string()))?
        .unwrap_or_else(|| decided.target_head.clone());
        let merged_tree = gitwork::tree_of(work.path(), &merge_commit)
            .map_err(|error| failed(error.to_string()))?;
        Ok(Some(MergeFacts {
            merge_commit,
            publication_head: decided.publication_head.clone(),
            target_branch: branch,
            target: decided.publication.target.as_str().to_owned(),
            merged_tree,
            result_tree_digest: decided.result_tree_digest.clone(),
            changed_paths: decided.changed_paths.clone(),
            redeploy_obligations: self.bars.redeploy_obligations(&decided.changed_paths),
        }))
    }

    /// Releases a parked merge on a human's digest-bound approval and
    /// performs it.
    ///
    /// An approval here does not *change* the verdict — it authorizes
    /// acting on a verdict the engine declined to act on alone. The
    /// binding is by digest: the approver names the verdict digest they
    /// read, and if re-evaluating the request now produces a different
    /// digest the evidence moved under them and the release refuses.
    /// That is the whole point of recording the verdict before acting.
    ///
    /// Two things an approval can never buy: a merge on a broken
    /// evidence chain (the digest would bind untrustworthy facts), and a
    /// merge the approver's own identity policy does not grant them.
    ///
    /// # Errors
    /// Returns [`EngineError`] when the request is not parked, the
    /// asserted digest is stale, the approver lacks authority, or the
    /// merge fails.
    pub async fn approve_and_merge(
        &self,
        request_id: Uuid,
        approver: &str,
        asserted_digest: Option<&str>,
        policy: &identity::IdentityPolicy,
        now: DateTime<Utc>,
    ) -> Result<MergeReport, EngineError> {
        if !approvals::is_principal(approver) {
            return Err(refused(format!(
                "approver must be a canonical principal (v1 form): {approver}"
            )));
        }
        policy
            .require(approver, identity::Action::Approve)
            .map_err(|error| refused(error.to_string()))?;

        let parked = self
            .parked_verdict_digest(request_id)
            .await?
            .ok_or_else(|| {
                refused(format!(
                    "request {request_id} has no recorded merge verdict"
                ))
            })?;
        if let Some(asserted) = asserted_digest
            && asserted != parked
        {
            return Err(refused(format!(
                "asserted verdict digest {asserted} is not the recorded verdict digest {parked}"
            )));
        }

        // Re-evaluate now. The approval is only honoured if the world
        // still looks exactly as it did when the operator read it.
        let mut decided = self.evaluate(request_id, now).await?;
        if decided.verdict.verdict_digest != parked {
            return Err(refused(format!(
                "the recorded verdict {parked} is stale: re-evaluating now yields {} ({}). \
                 Re-read the verdict before approving",
                decided.verdict.verdict_digest,
                decided.verdict.reasons.join("; ")
            )));
        }
        if decided.verdict.decision.merges() {
            return Err(refused(format!(
                "request {request_id} is not parked: the engine's verdict is {}",
                decided.verdict.decision.as_str()
            )));
        }
        if !decided
            .verdict
            .unmet
            .iter()
            .all(|predicate| *predicate != crate::predicates::Predicate::ChainVerified)
        {
            return Err(refused(
                "the evidence chain is broken; no approval can authorize a merge decided from \
                 untrustworthy evidence"
                    .to_owned(),
            ));
        }

        // Reserve and consume in the house idiom: the approval is a
        // durable, single-use, digest-bound row before any repository is
        // touched, so a crash mid-merge cannot leave the grant reusable.
        let store = approvals::Approvals::new(self.pool.clone());
        let approval_id = store
            .reserve(
                policy,
                identity::Action::Approve,
                &request_id.to_string(),
                record::MERGE_GATE,
                &parked,
                approver,
            )
            .await
            .map_err(|error| refused(error.to_string()))?;
        store
            .consume(&approval_id, &format!("merge:{request_id}"), &parked)
            .await
            .map_err(|error| failed(error.to_string()))?;

        // Base drift normally refuses — unless the operator already
        // merged the publication through the documented normal git
        // workflow, in which case the approval releases the *record* of
        // that merge instead of performing a second one.
        let adopted = if decided.pinned_base != decided.target_head {
            if let Some(facts) = self.adopt_operator_merge(&decided)? {
                decided.verdict.reasons.push(format!(
                    "merge.adopted-operator-merge:{}",
                    facts.merge_commit
                ));
                Some(facts)
            } else if self.allow_disjoint_base_drift
                && let Some(facts) = self.perform_disjoint_merge(&decided, now)?
            {
                decided.verdict.reasons.push(format!(
                    "merge.disjoint-base-merge:{}..{}",
                    decided.pinned_base, decided.target_head
                ));
                Some(facts)
            } else {
                return Err(refused(format!(
                    "approval {approval_id} is consumed but the merge refused: publication {} was \
                     built on base {}, which is no longer the head of {}",
                    decided.publication_head,
                    decided.pinned_base,
                    self.bars.target_branch()
                )));
            }
        } else {
            None
        };

        // The recorded decision for an approved release is the human's,
        // not the engine's: the verdict stands as written, and the merge
        // record carries the grant that authorized acting on it.
        decided.verdict.reasons.push(format!(
            "merge.released-by-approval:{approver} approval={approval_id}"
        ));
        let facts = match adopted {
            Some(facts) => facts,
            None => self.perform_merge(&decided, now)?,
        };
        let mut envelope = record::merge_envelope(
            &decided.terminal,
            &decided.verdict,
            &facts,
            decided.ci_green,
            now,
        );
        record::with_release_approval(&mut envelope, approver, &parked, now);
        let (merge_seq, _) = self.append(&envelope).await?;
        Ok(MergeReport {
            verdict: decided.verdict,
            verdict_seq: merge_seq,
            merged: Some(facts),
            merge_seq: Some(merge_seq),
            track_record: decided.track_record,
            execution_refusal: None,
        })
    }

    /// Reverts the merge the engine performed for a request.
    ///
    /// # Errors
    /// Returns [`EngineError`] when no merge is recorded, the revert
    /// refuses, or the chain append fails.
    pub async fn revert(
        &self,
        request_id: Uuid,
        reason: &str,
        actor: &str,
        now: DateTime<Utc>,
    ) -> Result<(RevertOutcome, i64), EngineError> {
        let records = self
            .evidence
            .get_by_request_id(&request_id.to_string())
            .await
            .map_err(|error| failed(error.to_string()))?;
        let terminal = record::terminal_execute_envelope(request_id, &records)
            .ok_or_else(|| refused(format!("request {request_id} has no execute evidence")))?;
        let events = record::scan_events(&records);
        let performed = events
            .iter()
            .rfind(|event| event.event == record::MergeEvent::Performed)
            .ok_or_else(|| refused(format!("request {request_id} has no recorded merge")))?;
        let commit = performed
            .commit
            .clone()
            .ok_or_else(|| refused("merge record names no commit".to_owned()))?;
        if events.iter().any(|event| {
            event.event == record::MergeEvent::Reverted && event.commit.as_deref() == Some(&commit)
        }) {
            return Err(refused(format!("merge {commit} is already reverted")));
        }
        let verdict = self
            .recorded_verdict(&records, request_id)
            .ok_or_else(|| refused("no recorded merge verdict to attribute the revert to"))?;
        let message = format!(
            "Revert merge {commit} for request {request_id}\n\nReason: {reason}\nBy: {actor}"
        );
        let timestamp = format!("{} +0000", now.timestamp());
        let outcome = revert::revert_local_merge(
            &self.repository,
            self.bars.target_branch(),
            &commit,
            &timestamp,
            &message,
        )
        .map_err(|error| refused(error.to_string()))?;
        let envelope = record::revert_envelope(&terminal, &verdict, &outcome, reason, actor, now);
        let (seq, _) = self.append(&envelope).await?;
        Ok((outcome, seq))
    }

    /// Records a human's post-hoc verdict on a sampled merge.
    ///
    /// # Errors
    /// Returns [`EngineError`] when the request has no sampled merge or
    /// the chain append fails.
    pub async fn record_sampled_review(
        &self,
        request_id: Uuid,
        reviewer: &str,
        review: SamplingVerdict,
        reasons: &[String],
        now: DateTime<Utc>,
    ) -> Result<i64, EngineError> {
        let records = self
            .evidence
            .get_by_request_id(&request_id.to_string())
            .await
            .map_err(|error| failed(error.to_string()))?;
        let terminal = record::terminal_execute_envelope(request_id, &records)
            .ok_or_else(|| refused(format!("request {request_id} has no execute evidence")))?;
        let verdict = self.recorded_verdict(&records, request_id).ok_or_else(|| {
            refused(format!(
                "request {request_id} has no recorded merge verdict"
            ))
        })?;
        if !verdict.sampled {
            return Err(refused(format!(
                "request {request_id} was not selected for sampled review"
            )));
        }
        let envelope =
            record::sampled_review_envelope(&terminal, &verdict, reviewer, review, reasons, now);
        let (seq, _) = self.append(&envelope).await?;
        Ok(seq)
    }

    /// The verdict record the engine last wrote for a request, rebuilt
    /// from the chain and digest-checked.
    fn recorded_verdict(
        &self,
        records: &[EvidenceRecord],
        request_id: Uuid,
    ) -> Option<MergeVerdict> {
        for record in records.iter().rev() {
            let Ok(envelope) = serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
            else {
                continue;
            };
            if envelope.request_id != request_id {
                continue;
            }
            if record::event_of(&envelope) != Some(record::MergeEvent::Verdict) {
                continue;
            }
            return rebuild_verdict(&envelope);
        }
        None
    }

    /// The verdict digest a parked request's release approval must bind.
    ///
    /// # Errors
    /// Returns [`EngineError::Failed`] when the chain cannot be read.
    pub async fn parked_verdict_digest(
        &self,
        request_id: Uuid,
    ) -> Result<Option<String>, EngineError> {
        let records = self
            .evidence
            .get_by_request_id(&request_id.to_string())
            .await
            .map_err(|error| failed(error.to_string()))?;
        Ok(record::latest_verdict_digest(&records, request_id))
    }

    async fn append(&self, envelope: &EvidenceEnvelopeV2) -> Result<(i64, String), EngineError> {
        let bytes = serde_json::to_vec(envelope)
            .map_err(|error| failed(format!("merge envelope is not serializable: {error}")))?;
        self.evidence
            .append(&bytes)
            .await
            .map_err(|error| failed(error.to_string()))
    }
}

/// Everything [`Engine::evaluate`] determined, before anything was
/// recorded or merged.
pub struct Decided {
    /// The request decided.
    pub request_id: Uuid,
    /// The terminal execute envelope the verdict was computed from.
    pub terminal: EvidenceEnvelopeV2,
    /// The publication the merge would consume.
    pub publication: PublicationRecord,
    /// The verdict.
    pub verdict: MergeVerdict,
    /// The track record it was computed against.
    pub track_record: TrackRecord,
    /// The target branch's current head.
    pub target_head: String,
    /// The publication branch's head.
    pub publication_head: String,
    /// The base the publication was built on.
    pub pinned_base: String,
    /// The paths the merge would change.
    pub changed_paths: Vec<String>,
    /// Whether the factory's own test stage passed on the result.
    pub ci_green: bool,
    /// The result-tree digest the terminal record bound.
    pub result_tree_digest: String,
}

/// The same verdict, parked, with one more named reason. Used when a
/// post-verdict fact (a stale base) makes an otherwise-merging verdict
/// unsafe to act on.
fn parked(verdict: &MergeVerdict, reason: &str) -> MergeVerdict {
    let mut parked = verdict.clone();
    parked.decision = MergeDecision::HoldForHuman;
    parked.effective_autonomy = crate::bars::Autonomy::Mandatory;
    parked.sampled = false;
    parked.reasons.push(reason.to_owned());
    parked.reasons.sort();
    parked.reasons.dedup();
    parked.verdict_digest = String::new();
    parked.verdict_digest = parked.recomputed_digest();
    parked
}

/// Rebuilds a verdict from the measures of a recorded verdict envelope.
///
/// Only the fields an approval or a later record needs are rebuilt; the
/// recorded `merge.verdict_digest` is carried through verbatim so the
/// digest binding still refers to the original verdict document rather
/// than to this reconstruction.
fn rebuild_verdict(envelope: &EvidenceEnvelopeV2) -> Option<MergeVerdict> {
    let measures = envelope.outcome.measures.as_deref().unwrap_or_default();
    let value = |key: &str| record::measure_value(measures, key).map(str::to_owned);
    let tier = |key: &str| {
        record::measure_value(measures, key)
            .and_then(|name| RiskTier::ALL.iter().copied().find(|t| t.as_str() == name))
    };
    let autonomy =
        |key: &str| record::measure_value(measures, key).and_then(crate::bars::Autonomy::from_name);
    let decision = match record::measure_value(measures, "decision")? {
        "merge" => MergeDecision::Merge,
        "sample-merge" => MergeDecision::SampleMerge,
        "hold-for-human" => MergeDecision::HoldForHuman,
        _ => return None,
    };
    Some(MergeVerdict {
        request_id: envelope.request_id,
        workflow: value("workflow")?,
        decision,
        declared_tier: tier("declared_tier")?,
        actual_tier: tier("actual_tier")?,
        effective_tier: tier("effective_tier")?,
        declared_autonomy: autonomy("declared_autonomy")?,
        effective_autonomy: autonomy("effective_autonomy")?,
        satisfied: Vec::new(),
        unmet: record::measure_values(measures, "unmet")
            .into_iter()
            .filter_map(crate::predicates::Predicate::from_name)
            .collect(),
        reasons: record::measure_values(measures, "reason")
            .into_iter()
            .map(str::to_owned)
            .collect(),
        sampled: record::measure_value(measures, "sampled") == Some("true"),
        promotion_eligible: record::measure_value(measures, "promotion_eligible") == Some("true"),
        bars_version: value("bars_version")?,
        bars_digest: value("bars_digest")?,
        verdict_digest: value("verdict_digest")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bars::Autonomy;
    use crate::predicates::Predicate;

    fn verdict() -> MergeVerdict {
        let mut verdict = MergeVerdict {
            request_id: Uuid::from_u128(3),
            workflow: WorkflowType::ExecutionLoop.as_str().to_owned(),
            decision: MergeDecision::SampleMerge,
            declared_tier: RiskTier::T0,
            actual_tier: RiskTier::T0,
            effective_tier: RiskTier::T0,
            declared_autonomy: Autonomy::Sampled,
            effective_autonomy: Autonomy::Sampled,
            satisfied: vec![Predicate::ChainVerified],
            unmet: Vec::new(),
            reasons: Vec::new(),
            sampled: true,
            promotion_eligible: false,
            bars_version: "merge-bars.v1".to_owned(),
            bars_digest: format!("sha256:{}", "a".repeat(64)),
            verdict_digest: String::new(),
        };
        verdict.verdict_digest = verdict.recomputed_digest();
        verdict
    }

    #[test]
    fn parking_a_verdict_names_the_reason_and_re_digests() {
        let original = verdict();
        let parked = parked(&original, "merge.base-drift:stale");
        assert_eq!(parked.decision, MergeDecision::HoldForHuman);
        assert_eq!(parked.effective_autonomy, Autonomy::Mandatory);
        assert!(!parked.sampled);
        assert!(
            parked
                .reasons
                .contains(&"merge.base-drift:stale".to_owned())
        );
        assert!(parked.digest_is_intact());
        assert_ne!(parked.verdict_digest, original.verdict_digest);
    }
}
