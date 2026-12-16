//! Database-gated end-to-end tests of the merge engine (SALSA-3-26 ACs
//! 1, 4, 5, 6) against a real disposable PostgreSQL carrying the
//! evidence, approvals, publication, and artifact schemas, and a real
//! local git repository standing in for the `local` publication target.
//!
//! What these prove that the pure tests cannot: that the verdict reaches
//! the chain *before* any git operation; that the shipped revert
//! automation actually returns a merged target to its prior tree; that a
//! parked merge is releasable only by an approval bound to the exact
//! verdict digest; and that sampled merges leave chain-recorded review
//! entries.
//!
//! `#[ignore]`d: they require a disposable PostgreSQL with the factory
//! role topology (infra/compose) via `MAMBO_TEST_ADMIN_DATABASE_URL`,
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, and `MAMBO_TEST_WRITER_DATABASE_URL`.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use chrono::{TimeZone, Utc};
use contracts::{ModelInvocation, RiskTier, SamplingVerdict, StageVerdict};
use evidence::EvidenceStore;
use gh::persistence::{PublicationLedger, PublicationRecord, PublicationTarget};
use gh::publish::publication_branch;
use identity::IdentityPolicy;
use merge::evaluator::MergeDecision;
use merge::record::{self, MergeEvent};
use merge::{Engine, EngineError};
use orchestration::execution::machine::{
    CompletedStageRecord, EnvelopeIdentity, ExecStage, NamedDigest, TerminalOutcome,
    build_terminal_envelope,
};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable database.
// ---------------------------------------------------------------------

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

struct Disposable {
    writer: PgPool,
    maintenance: PgPool,
    database: String,
}

/// Applies every `*.sql` under a crate's `migrations/` directory, in
/// filename order — the MAMBO-3-64 rule, so a migration added later is
/// picked up here instead of silently skipped.
async fn apply_migrations(migrator: &PgPool, crate_dir: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_dir)
        .join("migrations");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|err| panic!("read migrations dir {}: {err}", dir.display()))
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sql"))
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "no migrations found under {}",
        dir.display()
    );
    for path in &files {
        let sql = std::fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
        sqlx::raw_sql(&sql)
            .execute(migrator)
            .await
            .unwrap_or_else(|err| panic!("apply {}: {err}", path.display()));
    }
}

async fn disposable_db() -> Disposable {
    let database = format!(
        "mambo_merge_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    );
    let maintenance = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();
    let migrator = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    for crate_dir in ["evidence", "approvals", "artifact-store", "gh"] {
        apply_migrations(&migrator, crate_dir).await;
    }
    migrator.close().await;
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    Disposable {
        writer,
        maintenance,
        database,
    }
}

impl Disposable {
    async fn drop_database(self) {
        self.writer.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.maintenance)
            .await
            .unwrap();
        self.maintenance.close().await;
    }
}

// ---------------------------------------------------------------------
// The factory root the engine reads policy from.
// ---------------------------------------------------------------------

/// A trusted root carrying the bar file and the locked-path globs. Tests
/// that are asserting the *shipped* posture copy the real bar file in;
/// tests exercising a policy variation write their own.
fn trusted_root(bars_toml: Option<&str>) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("temp root");
    std::fs::create_dir_all(root.path().join("config")).expect("config dir");
    let contents = match bars_toml {
        Some(toml) => toml.to_owned(),
        None => std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/merge-bars.v1.toml"),
        )
        .expect("the shipped bar file"),
    };
    std::fs::write(root.path().join("config/merge-bars.v1.toml"), contents).expect("bars");
    std::fs::write(
        root.path().join(".lockedfiles"),
        "contracts/schemas/**\ndocs/architecture/adr/**\ndocs/policies/**\n",
    )
    .expect("lockedfiles");
    root
}

/// A bar that requires only what a minimal fixture can honestly show, so
/// the durable tests exercise the engine's ordering and git work rather
/// than re-litigating predicate logic (that is `policy.rs`'s job).
const MERGING_BARS: &str = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T0]
autonomy = "sampled"
required = ["terminal-outcome-accepted", "result-tree-bound", "chain-verified"]

[bars.execution-loop.T1]
autonomy = "sampled"
required = ["terminal-outcome-accepted", "result-tree-bound", "chain-verified"]

[[services]]
name = "docs"
prefixes = ["docs/"]
"#;

/// The same bars, but withholding autonomy at T0 — the parked path.
const PARKING_BARS: &str = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T0]
autonomy = "mandatory"
required = ["terminal-outcome-accepted", "result-tree-bound", "chain-verified"]
"#;

// ---------------------------------------------------------------------
// The publication target: a real local repository.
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

struct Target {
    #[expect(dead_code, reason = "keeps the temp directory alive")]
    dir: tempfile::TempDir,
    bare: PathBuf,
}

impl Target {
    /// A bare repository with `main` at one seed commit.
    fn seeded() -> (Self, String) {
        let dir = tempfile::tempdir().expect("temp target");
        let bare = dir.path().join("target.git");
        let seed = dir.path().join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        git(
            dir.path(),
            &["init", "-q", "--bare", bare.to_str().unwrap()],
        );
        git(&seed, &["init", "-q"]);
        std::fs::write(seed.join("README.md"), "# seed\n").unwrap();
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "-q", "-m", "seed"]);
        git(
            &seed,
            &["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"],
        );
        let head = git(&seed, &["rev-parse", "HEAD"]);
        (Self { dir, bare }, head)
    }

    fn path(&self) -> &Path {
        &self.bare
    }

    /// Publishes `files` as the publication branch of `request_id`,
    /// parented on `base`, exactly as the local publication target does.
    /// Returns the published head sha.
    fn publish(&self, request_id: Uuid, base: &str, files: &[(&str, &str)]) -> String {
        let work = tempfile::tempdir().expect("temp work");
        git(work.path(), &["init", "-q"]);
        git(
            work.path(),
            &["fetch", "-q", self.bare.to_str().unwrap(), base],
        );
        git(work.path(), &["checkout", "-q", "FETCH_HEAD"]);
        for (path, contents) in files {
            let full = work.path().join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(full, contents).unwrap();
        }
        git(work.path(), &["add", "-A"]);
        git(work.path(), &["commit", "-q", "-m", "published result"]);
        let head = git(work.path(), &["rev-parse", "HEAD"]);
        let branch = publication_branch(request_id);
        git(
            work.path(),
            &[
                "push",
                "-q",
                self.bare.to_str().unwrap(),
                &format!("HEAD:refs/heads/{branch}"),
            ],
        );
        head
    }

    fn branch_head(&self, branch: &str) -> Option<String> {
        let output = std::process::Command::new("git")
            .arg("--git-dir")
            .arg(&self.bare)
            .args(["rev-parse", &format!("refs/heads/{branch}")])
            .output()
            .unwrap();
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Runs git against the bare target by `--git-dir`, which works
    /// regardless of the host's `safe.bareRepository` setting.
    fn bare_git(&self, args: &[&str]) -> std::process::Output {
        std::process::Command::new("git")
            .arg("--git-dir")
            .arg(&self.bare)
            .args(args)
            .output()
            .unwrap()
    }

    fn tree_of(&self, rev: &str) -> String {
        let output = self.bare_git(&["rev-parse", &format!("{rev}^{{tree}}")]);
        assert!(
            output.status.success(),
            "rev-parse {rev}^{{tree}}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn set_branch(&self, branch: &str, commit: &str) {
        let output = self.bare_git(&["update-ref", &format!("refs/heads/{branch}"), commit]);
        assert!(
            output.status.success(),
            "update-ref: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn file_at(&self, rev: &str, path: &str) -> Option<String> {
        let output = self.bare_git(&["show", &format!("{rev}:{path}")]);
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

// ---------------------------------------------------------------------
// The evidence fixture.
// ---------------------------------------------------------------------

fn stage(
    kind: ExecStage,
    verdict: StageVerdict,
    artifacts: Vec<NamedDigest>,
    performer: Option<&str>,
) -> CompletedStageRecord {
    CompletedStageRecord {
        stage: kind,
        stage_id: Uuid::now_v7(),
        attempt: 1,
        verdict,
        started_at: Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
        ended_at: Utc.timestamp_opt(1_700_000_060, 0).unwrap(),
        inputs: vec![NamedDigest::new(
            "ticket.v1",
            &format!("sha256:{}", "7".repeat(64)),
        )],
        artifacts,
        invocations: performer.map_or_else(Vec::new, |identity| {
            vec![ModelInvocation {
                provider: "fixture-provider".to_owned(),
                model: identity.to_owned(),
                input_tokens: 10,
                cached_input_tokens: None,
                output_tokens: 5,
                cost_usd: Some(0.01),
                accounting: contracts::Accounting::GatewayMetered,
                imputation_method: None,
            }]
        }),
        performer: performer.map(str::to_owned),
        measures: vec![],
    }
}

/// Appends one accepted terminal execute envelope for `request_id`
/// binding `result_tree_digest`, and returns its chain sequence.
async fn seed_terminal(
    pool: &PgPool,
    request_id: Uuid,
    tier: RiskTier,
    result_tree_digest: &str,
) -> i64 {
    let envelope = build_terminal_envelope(
        &EnvelopeIdentity {
            request_id,
            planning_request_id: Uuid::now_v7(),
            workflow_version: "execution-workflow.v1".to_owned(),
            policy_version: "policy.v1".to_owned(),
            target_refs: vec!["mario-guerra/mambo@main".to_owned()],
            risk_tier: tier,
            budget_usd: 15.0,
            binding_measures: Vec::new(),
            consumption: None,
        },
        &[
            stage(
                ExecStage::Code,
                StageVerdict::Report,
                vec![NamedDigest::new(
                    "patch.v1",
                    &format!("sha256:{}", "1".repeat(64)),
                )],
                Some("identity-coder"),
            ),
            stage(
                ExecStage::Review,
                StageVerdict::Go,
                vec![NamedDigest::new(
                    "review.v1",
                    &format!("sha256:{}", "2".repeat(64)),
                )],
                Some("identity-reviewer"),
            ),
            stage(
                ExecStage::Test,
                StageVerdict::Pass,
                vec![NamedDigest::new("result-tree.v1", result_tree_digest)],
                None,
            ),
        ],
        &TerminalOutcome::Converged {
            result_tree_digest: result_tree_digest.to_owned(),
        },
    );
    let store = EvidenceStore::new(pool.clone());
    let (seq, _) = store
        .append(&serde_json::to_vec(&envelope).unwrap())
        .await
        .expect("terminal envelope must be appendable");
    seq
}

/// The result-tree digest the publication ledger and the terminal record
/// must agree on. The merge engine never recomputes it from a working
/// tree; it only checks that the two recorded facts match.
fn result_tree_digest(seed: u8) -> String {
    format!("sha256:{}", format!("{seed:x}").repeat(64))
}

async fn seed_publication(pool: &PgPool, request_id: Uuid, head_sha: &str, digest: &str) {
    PublicationLedger::new(pool.clone())
        .insert(&PublicationRecord {
            request_id,
            result_tree_digest: digest.to_owned(),
            branch: publication_branch(request_id),
            head_sha: head_sha.to_owned(),
            target: PublicationTarget::Local,
            pr_number: None,
            pr_url: None,
            comment_id: None,
            created_at: Utc::now(),
        })
        .await
        .expect("publication record must insert");
}

/// The identity policy the approval path is checked against. Written as
/// data in the test's own root so the test states the grant it relies on
/// rather than inheriting the factory's live policy.
fn identity_policy() -> IdentityPolicy {
    let root = tempfile::tempdir().expect("temp identity root");
    let path = root.path().join("identity.v1.toml");
    std::fs::write(
        &path,
        r#"
version = 1

[[principals]]
id = "operator/test-operator"
kind = "operator"
description = "The accountable human of this fixture"
roles = ["operator"]

[[principals]]
id = "service/orchestration"
kind = "service"
description = "A service principal holding no approval grant"
roles = ["service"]

[[roles]]
name = "operator"
actions = ["approve", "revoke", "resolve-escalation"]

[[roles]]
name = "service"
actions = ["dispatch", "append-evidence"]
"#,
    )
    .expect("write identity policy");
    IdentityPolicy::load(&path).expect("identity policy must load")
}

// ---------------------------------------------------------------------
// AC1 — the verdict reaches the chain before any git operation.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (infra/compose role topology)"]
async fn the_verdict_is_recorded_before_the_merge_commit_exists() {
    let db = disposable_db().await;
    let (target, base) = Target::seeded();
    let root = trusted_root(Some(MERGING_BARS));
    let request_id = Uuid::now_v7();
    let digest = result_tree_digest(0xa);

    let head = target.publish(
        request_id,
        "refs/heads/main",
        &[("docs/note.md", "published\n")],
    );
    seed_terminal(&db.writer, request_id, RiskTier::T0, &digest).await;
    seed_publication(&db.writer, request_id, &head, &digest).await;

    let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
    let report = engine
        .decide(request_id, Utc::now())
        .await
        .expect("the engine must reach a verdict");

    assert_eq!(report.verdict.decision, MergeDecision::SampleMerge);
    let facts = report.merged.as_ref().expect("the verdict merged");

    // Ordering, read off the chain itself: the verdict's sequence is
    // strictly lower than the merge record's, and the merge record is the
    // first record that names a commit.
    let merge_seq = report.merge_seq.expect("a merge record");
    assert!(
        report.verdict_seq < merge_seq,
        "verdict seq {} must precede merge seq {merge_seq}",
        report.verdict_seq
    );
    let records = EvidenceStore::new(db.writer.clone())
        .get_by_request_id(&request_id.to_string())
        .await
        .unwrap();
    let events = record::scan_events(&records);
    let kinds: Vec<MergeEvent> = events.iter().map(|event| event.event).collect();
    assert_eq!(
        kinds,
        vec![MergeEvent::Verdict, MergeEvent::Performed],
        "the chain must narrate decide-then-act"
    );
    assert_eq!(
        events[0].verdict_digest.as_deref(),
        Some(report.verdict.verdict_digest.as_str())
    );

    // And the merge is real: main advanced to the merge commit, which
    // carries the published tree.
    assert_eq!(
        target.branch_head("main").as_deref(),
        Some(&*facts.merge_commit)
    );
    assert_eq!(target.tree_of(&facts.merge_commit), facts.merged_tree);
    assert_eq!(
        target
            .file_at(&facts.merge_commit, "docs/note.md")
            .as_deref(),
        Some("published\n")
    );
    assert!(target.file_at(&facts.merge_commit, "README.md").is_some());
    assert_ne!(target.branch_head("main").as_deref(), Some(base.as_str()));

    // The merge record names the redeploy obligation the bar maps.
    assert_eq!(facts.redeploy_obligations, vec!["docs".to_owned()]);

    // The chain is clean after the whole round trip.
    assert!(matches!(
        evidence::verify_chain(&db.writer).await.unwrap(),
        evidence::ChainVerification::Clean { .. }
    ));
    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (infra/compose role topology)"]
async fn a_stale_publication_base_refuses_and_records_the_refusal() {
    let db = disposable_db().await;
    let (target, _base) = Target::seeded();
    let root = trusted_root(Some(MERGING_BARS));
    let request_id = Uuid::now_v7();
    let digest = result_tree_digest(0xb);

    let head = target.publish(
        request_id,
        "refs/heads/main",
        &[("docs/note.md", "published\n")],
    );
    // Someone else lands on main after the publication was built.
    let other = Uuid::now_v7();
    let drifted = target.publish(other, "refs/heads/main", &[("docs/other.md", "drift\n")]);
    target.set_branch("main", &drifted);

    seed_terminal(&db.writer, request_id, RiskTier::T0, &digest).await;
    seed_publication(&db.writer, request_id, &head, &digest).await;

    let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
    let report = engine
        .decide(request_id, Utc::now())
        .await
        .expect("verdict");
    assert!(report.merged.is_none(), "a stale base must not merge");
    let refusal = report
        .execution_refusal
        .as_deref()
        .expect("the refusal must be reported");
    assert!(refusal.contains("republish"), "refusal: {refusal}");
    assert_eq!(
        target.branch_head("main").as_deref(),
        Some(drifted.as_str())
    );

    // Both the verdict and the refusal are on the chain.
    let records = EvidenceStore::new(db.writer.clone())
        .get_by_request_id(&request_id.to_string())
        .await
        .unwrap();
    let events = record::scan_events(&records);
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .all(|event| event.event == MergeEvent::Verdict)
    );
    assert_eq!(events[1].decision, Some(MergeDecision::HoldForHuman));
    db.drop_database().await;
}

// ---------------------------------------------------------------------
// AC4 — revert automation on a real merge.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (infra/compose role topology)"]
async fn a_merged_result_reverts_cleanly_and_the_chain_stays_verified() {
    let db = disposable_db().await;
    let (target, base) = Target::seeded();
    let root = trusted_root(Some(MERGING_BARS));
    let request_id = Uuid::now_v7();
    let digest = result_tree_digest(0xc);
    let base_tree = target.tree_of(&base);

    let head = target.publish(
        request_id,
        "refs/heads/main",
        &[("docs/note.md", "published\n")],
    );
    seed_terminal(&db.writer, request_id, RiskTier::T0, &digest).await;
    seed_publication(&db.writer, request_id, &head, &digest).await;

    let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
    let report = engine
        .decide(request_id, Utc::now())
        .await
        .expect("verdict");
    let merge_commit = report.merged.expect("merged").merge_commit;
    assert_eq!(
        target.file_at(&merge_commit, "docs/note.md").as_deref(),
        Some("published\n")
    );

    let (outcome, seq) = engine
        .revert(
            request_id,
            "the merged change broke a downstream check",
            "operator/test-operator",
            Utc::now(),
        )
        .await
        .expect("the shipped revert automation must undo the merge");

    assert_eq!(outcome.reverted_merge, merge_commit);
    // The working tree is restored: the revert commit's tree is the tree
    // main had before the merge, byte for byte.
    assert_eq!(outcome.restored_tree, base_tree);
    assert_eq!(target.tree_of(&outcome.revert_commit), base_tree);
    assert_eq!(
        target.branch_head("main").as_deref(),
        Some(&*outcome.revert_commit)
    );
    assert!(
        target
            .file_at(&outcome.revert_commit, "docs/note.md")
            .is_none(),
        "the merged file must be gone after the revert"
    );
    // History is preserved rather than rewritten: the merge is still
    // reachable, so the audit trail survives the undo.
    assert!(
        target.file_at(&merge_commit, "docs/note.md").is_some(),
        "the merge commit itself must still exist"
    );

    // The revert is on the chain, and the chain still verifies.
    let records = EvidenceStore::new(db.writer.clone())
        .get_by_request_id(&request_id.to_string())
        .await
        .unwrap();
    let events = record::scan_events(&records);
    assert_eq!(
        events.last().map(|event| event.event),
        Some(MergeEvent::Reverted)
    );
    assert_eq!(
        events.last().and_then(|e| e.commit.clone()),
        Some(merge_commit.clone())
    );
    assert!(records.iter().any(|record| record.seq == seq));
    assert!(matches!(
        evidence::verify_chain(&db.writer).await.unwrap(),
        evidence::ChainVerification::Clean { .. }
    ));

    // And the revert demotes: the same cell no longer merges unattended.
    let observations = engine.observations().await.unwrap();
    let track = merge::TrackRecord::derive(
        &observations,
        merge::WorkflowType::ExecutionLoop,
        RiskTier::T0,
        Utc::now(),
    );
    assert!(track.demoted, "a revert must demote the cell");
    assert_eq!(track.reverts, 1);

    // Reverting twice refuses rather than inventing a second undo.
    let second = engine
        .revert(request_id, "again", "operator/test-operator", Utc::now())
        .await;
    assert!(matches!(second, Err(EngineError::Refused(_))));
    db.drop_database().await;
}

// ---------------------------------------------------------------------
// AC5 — parked merges, released only by a digest-bound approval.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (infra/compose role topology)"]
async fn a_parked_merge_names_its_reason_and_releases_only_on_the_bound_digest() {
    let db = disposable_db().await;
    let (target, _base) = Target::seeded();
    let root = trusted_root(Some(PARKING_BARS));
    let request_id = Uuid::now_v7();
    let digest = result_tree_digest(0xd);
    let policy = identity_policy();

    let head = target.publish(
        request_id,
        "refs/heads/main",
        &[("docs/note.md", "published\n")],
    );
    seed_terminal(&db.writer, request_id, RiskTier::T0, &digest).await;
    seed_publication(&db.writer, request_id, &head, &digest).await;

    let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
    let parked = engine
        .decide(request_id, Utc::now())
        .await
        .expect("verdict");
    assert_eq!(parked.verdict.decision, MergeDecision::HoldForHuman);
    assert!(parked.merged.is_none());
    assert_eq!(
        target
            .branch_head(&publication_branch(request_id))
            .as_deref(),
        Some(&*head)
    );

    // The park is visible as an escalation, with the verdict digest an
    // approval must bind.
    let bound = engine
        .parked_verdict_digest(request_id)
        .await
        .unwrap()
        .expect("a parked merge must publish the digest to approve");
    assert_eq!(bound, parked.verdict.verdict_digest);
    assert!(merge::approvals_digest_shape(&bound));

    // A wrong digest cannot release it.
    let wrong = format!("sha256:{}", "e".repeat(64));
    let refused = engine
        .approve_and_merge(
            request_id,
            "operator/test-operator",
            Some(&wrong),
            &policy,
            Utc::now(),
        )
        .await;
    assert!(
        matches!(refused, Err(EngineError::Refused(_))),
        "a mismatched digest must refuse"
    );
    assert!(target.branch_head("main").is_some());

    // A principal the policy does not grant cannot release it either.
    let denied = engine
        .approve_and_merge(
            request_id,
            "service/orchestration",
            Some(&bound),
            &policy,
            Utc::now(),
        )
        .await;
    assert!(matches!(denied, Err(EngineError::Refused(_))));

    // The correct digest, from a granted principal, releases it.
    let released = engine
        .approve_and_merge(
            request_id,
            "operator/test-operator",
            Some(&bound),
            &policy,
            Utc::now(),
        )
        .await
        .expect("the bound approval must release the park");
    let facts = released.merged.expect("the released verdict merges");
    assert_eq!(
        target.branch_head("main").as_deref(),
        Some(&*facts.merge_commit)
    );

    // The grant is durable and single-use: the same approval cannot
    // release a second merge.
    let reused = engine
        .approve_and_merge(
            request_id,
            "operator/test-operator",
            Some(&bound),
            &policy,
            Utc::now(),
        )
        .await;
    assert!(
        reused.is_err(),
        "a consumed approval must not authorize a second merge"
    );

    // And the merge record carries the approval, by digest.
    let records = EvidenceStore::new(db.writer.clone())
        .get_by_request_id(&request_id.to_string())
        .await
        .unwrap();
    let merged = records
        .iter()
        .filter_map(|r| serde_json::from_slice::<contracts::EvidenceEnvelopeV2>(&r.envelope).ok())
        .find(|envelope| record::event_of(envelope) == Some(MergeEvent::Performed))
        .expect("a merge record");
    let approvals = merged.approvals.as_deref().expect("an approval entry");
    assert_eq!(approvals.len(), 1);
    assert_eq!(approvals[0].gate, record::MERGE_GATE);
    assert_eq!(approvals[0].approver, "operator/test-operator");
    assert_eq!(approvals[0].approved_digest, bound);

    assert!(matches!(
        evidence::verify_chain(&db.writer).await.unwrap(),
        evidence::ChainVerification::Clean { .. }
    ));
    db.drop_database().await;
}

// ---------------------------------------------------------------------
// AC6 — sampled merges leave chain-recorded review entries.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (infra/compose role topology)"]
async fn sampled_merges_queue_for_review_and_a_rejection_demotes() {
    let db = disposable_db().await;
    let (target, _base) = Target::seeded();
    let root = trusted_root(Some(MERGING_BARS));

    // A population of publications in the same cell, merged in order.
    let mut sampled = Vec::new();
    let mut merged = 0_u32;
    for index in 0..12_u32 {
        let request_id = Uuid::now_v7();
        let digest = format!("sha256:{:064x}", u128::from(index) + 0x1000);
        let base = target.branch_head("main").expect("main exists");
        let head = target.publish(
            request_id,
            &base,
            &[("docs/note.md", &format!("published {index}\n"))],
        );
        seed_terminal(&db.writer, request_id, RiskTier::T0, &digest).await;
        seed_publication(&db.writer, request_id, &head, &digest).await;

        let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
        let report = engine
            .decide(request_id, Utc::now())
            .await
            .expect("verdict");
        assert_eq!(report.verdict.decision, MergeDecision::SampleMerge);
        assert!(report.merged.is_some(), "run {index} did not merge");
        merged += 1;
        if report.verdict.sampled {
            sampled.push(request_id);
        }
    }

    assert!(
        u32::try_from(sampled.len()).unwrap() * 100 >= merged * 10,
        "only {} of {merged} merges were queued for review",
        sampled.len()
    );

    // Every sampled merge is chain-recorded as sampled, which is what
    // makes the queue readable without a side table.
    let store = EvidenceStore::new(db.writer.clone());
    for request_id in &sampled {
        let records = store
            .get_by_request_id(&request_id.to_string())
            .await
            .unwrap();
        let events = record::scan_events(&records);
        assert!(
            events
                .iter()
                .any(|event| event.event == MergeEvent::Performed && event.sampled),
            "sampled merge {request_id} is not marked sampled on the chain"
        );
    }

    // A reviewer's rejection is recorded and demotes the cell.
    let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
    let reviewed = sampled[0];
    engine
        .record_sampled_review(
            reviewed,
            "operator/test-operator",
            SamplingVerdict::Reject,
            &["the merged change does not do what the ticket asked".to_owned()],
            Utc::now(),
        )
        .await
        .expect("a sampled review must record");

    let records = store
        .get_by_request_id(&reviewed.to_string())
        .await
        .unwrap();
    let events = record::scan_events(&records);
    let review = events
        .iter()
        .find(|event| event.event == MergeEvent::SampledReview)
        .expect("the review must be on the chain");
    assert!(review.policy_violation, "a rejection is a policy violation");

    let observations = engine.observations().await.unwrap();
    let track = merge::TrackRecord::derive(
        &observations,
        merge::WorkflowType::ExecutionLoop,
        RiskTier::T0,
        Utc::now(),
    );
    assert!(track.demoted, "a rejected sample must demote the cell");
    assert_eq!(track.policy_violations, 1);

    // An unsampled merge cannot be reviewed: the review surface reflects
    // the queue, it does not invent entries.
    assert!(matches!(
        engine
            .record_sampled_review(
                Uuid::now_v7(),
                "operator/test-operator",
                SamplingVerdict::Accept,
                &[],
                Utc::now(),
            )
            .await,
        Err(EngineError::Refused(_) | EngineError::NotFound(_))
    ));

    assert!(matches!(
        evidence::verify_chain(&db.writer).await.unwrap(),
        evidence::ChainVerification::Clean { .. }
    ));
    db.drop_database().await;
}

// ---------------------------------------------------------------------
// Refusals that precede every read.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (infra/compose role topology)"]
async fn a_request_with_no_publication_is_refused_before_any_git_work() {
    let db = disposable_db().await;
    let (target, _base) = Target::seeded();
    let root = trusted_root(Some(MERGING_BARS));
    let request_id = Uuid::now_v7();
    seed_terminal(
        &db.writer,
        request_id,
        RiskTier::T0,
        &result_tree_digest(0xe),
    )
    .await;

    let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
    let outcome = engine.decide(request_id, Utc::now()).await;
    match outcome {
        Err(EngineError::Refused(detail)) => {
            assert!(
                detail.contains("publish before merging"),
                "detail: {detail}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    // Nothing was recorded: a refusal before a verdict is not a decision.
    let records = EvidenceStore::new(db.writer.clone())
        .get_by_request_id(&request_id.to_string())
        .await
        .unwrap();
    assert!(record::scan_events(&records).is_empty());
    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (infra/compose role topology)"]
async fn a_publication_disagreeing_with_the_terminal_record_parks() {
    let db = disposable_db().await;
    let (target, _base) = Target::seeded();
    let root = trusted_root(None); // the shipped bars, which require agreement
    let request_id = Uuid::now_v7();

    let head = target.publish(
        request_id,
        "refs/heads/main",
        &[("docs/note.md", "published\n")],
    );
    seed_terminal(
        &db.writer,
        request_id,
        RiskTier::T0,
        &result_tree_digest(0x1),
    )
    .await;
    // The ledger records a different tree than the terminal record bound.
    seed_publication(&db.writer, request_id, &head, &result_tree_digest(0x2)).await;

    let engine = Engine::new(db.writer.clone(), root.path(), target.path()).expect("engine");
    let report = engine
        .decide(request_id, Utc::now())
        .await
        .expect("verdict");
    assert_eq!(report.verdict.decision, MergeDecision::HoldForHuman);
    assert!(
        report
            .verdict
            .unmet
            .contains(&merge::Predicate::PublicationDigestAgreement),
        "the disagreement must be named: {:?}",
        report.verdict.unmet
    );
    assert!(report.merged.is_none());
    db.drop_database().await;
}
