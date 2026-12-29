# MAMBO-4754-01-AUTOMERGE — phase-0 verified facts

**Ticket:** MAMBO-4754-01-AUTOMERGE (engine-native auto-merge and
program-dispatch recovery)
**Verified against:** `main` base commit
`6a0fb64c7586f188e34facfefcf3f193ff87e170` (2026-12-29)
**Verification method:** direct reading of the tree at the base commit, plus
`cargo tree -p orchestration -e features -i tokio --offline`.
This report is committed before any implementation change; every `file:line`
below cites the base tree.

## 1. Existing merge-engine API (consumed, not changed)

- `crates/merge/src/engine.rs:41-49` — `pub enum EngineError { Refused(String),
  Failed(String), NotFound(String) }`; `Display` prefixes `merge refused:` /
  `merge failed:` and `std::error::Error` is implemented.
- `crates/merge/src/engine.rs:72-88` — `pub struct MergeReport { pub verdict:
  MergeVerdict, pub verdict_seq: i64, pub merged: Option<MergeFacts>,
  pub merge_seq: Option<i64>, pub track_record: TrackRecord,
  pub execution_refusal: Option<String> }`.
- `crates/merge/src/engine.rs:90-103` — `pub struct Engine` owns the writer
  `PgPool`, an `EvidenceStore`, a `PublicationLedger`, the repository root,
  the local publication target, the loaded `MergeBars`, and
  `allow_disjoint_base_drift: bool`.
- `crates/merge/src/engine.rs:116-118` — `pub fn new(pool: PgPool, root: &Path,
  repository: &Path) -> Result<Self, EngineError>`; an unloadable bar file is
  `EngineError::Refused`.
- `crates/merge/src/engine.rs:134-137` — `pub const fn
  with_disjoint_merge_queue(mut self, enabled: bool) -> Self`; default is
  `false` (`crates/merge/src/engine.rs:126`).
- `crates/merge/src/engine.rs:184-190` — `pub async fn decide(&self,
  request_id: Uuid, now: DateTime<Utc>) -> Result<MergeReport, EngineError>`;
  a `hold-for-human` verdict is `Ok(MergeReport)`, not an error.
- `crates/merge/src/engine.rs:199-201` — `pub async fn evaluate(&self,
  request_id: Uuid, now: DateTime<Utc>) -> Result<Decided, EngineError>`
  (verdict only, no recording or acting).
- `crates/merge/src/engine.rs:488-495` and `558-563` — `perform_merge` and
  `perform_disjoint_merge` are private; the disjoint path uses
  `gh::gitwork::three_way_merge_commit` (`crates/gh/src/gitwork.rs:441-450`)
  which runs `git merge-tree --write-tree` and fails closed on conflict.
- `crates/merge/src/engine.rs:675-681` — `adopt_operator_merge` is private and
  returns `EngineError::Refused` for an unsafe operator merge.
- `crates/merge/src/bars.rs:147-151` — `pub struct MergeBars`; `:226-228`
  `pub fn load_from_root(root: &Path) -> Result<Self, BarsError>`; `:339-341`
  `pub fn target_branch(&self) -> &str`.
- `crates/mambo-cli/src/merge.rs:65-69` — the existing `mambo merge` surface
  already parses `MAMBO_MERGE_QUEUE_DISJOINT` as `trim() != "0"`, defaulting
  to `true`, and calls `with_disjoint_merge_queue(disjoint_merge_queue)`.

## 2. Merge evidence record shapes (consumed, not changed)

- `crates/merge/src/record.rs:44` — `pub const MERGE_GATE: &str =
  "merge-policy"`.
- `crates/merge/src/record.rs:54-66` — `pub enum MergeEvent { Verdict,
  Performed, SampledReview, Reverted }`; canonical spellings at `:68-77`
  (`"verdict"`, `"performed"`, `"sampled-review"`, `"reverted"`).
- `crates/merge/src/record.rs:92-96` — `pub fn measure(key: &str, value:
  &str) -> String` stamps `merge.<key>=<value>`; `:106-119` `measure_value`
  reads the single value of a key; `:121-133` `measure_values` reads repeated
  values.
- `crates/merge/src/record.rs:341-403` — `pub fn verdict_envelope(source,
  verdict, at) -> EvidenceEnvelopeV2`; a `HoldForHuman` verdict records
  `outcome.status = escalated`, an escalation at `merge-policy`, and the
  `merge.decision=hold-for-human` measure.
- `crates/merge/src/record.rs:405-421` — `pub struct MergeFacts { merge_commit,
  publication_head, target_branch, target, merged_tree, result_tree_digest,
  changed_paths, redeploy_obligations }`.
- `crates/merge/src/record.rs:432-497` — `pub fn merge_envelope(...)` stamps
  `merge.event=performed`, `merge.commit=<sha>`, and related measures.
- `crates/merge/src/record.rs:648-711` — `pub fn scan_events(records:
  &[EvidenceRecord]) -> Vec<ScannedEvent>` skips records without a known
  `merge.event=` measure.
- `crates/orchestration/src/program_dispatch/facts.rs:52` and `:57` — the
  dispatch layer reads the literal measures `merge.event=performed` and
  `merge.commit=` without linking `merge` (its `:1166-1235` helpers
  `member_merge_commit` and `unmerged_merge_obligations` currently check
  performed-merge only; the hold-for-human terminal check is the gap this
  ticket closes).
- `crates/evidence/src/lib.rs:20-28` — `pub struct EvidenceRecord { pub seq:
  i64, pub request_id: String, pub prev_record_hash: String,
  pub record_hash: String, pub envelope: Vec<u8> }`.
- `crates/evidence/src/lib.rs:145-227` — `EvidenceStore::append` and
  `append_latest_idempotent`; `:457-475` `get_by_request_id`; `:501` 
  `pub async fn verify_chain(pool)`.
- `crates/contracts/src/lib.rs:22` — `pub const EVIDENCE_SCHEMA_VERSION_V2: &str
  = "evidence-envelope.v2"`; `:369` `OutcomeStatus` vocabulary
  (`pending`, `accepted`, `rejected`, `abandoned`, `escalated`); `:382`
  `AcceptanceBasis`; `:778-784` `EscalationRecordV1 { gate, iterations,
  defects, disposition }`; `:813-839` `EvidenceEnvelopeV2`; `:858-871`
  `EvidenceOutcomeV2 { status, acceptance_basis, measures, escalation,
  disposition }`.
- `crates/evidence/src/lib.rs:955-984` — v2 validation delegates to v1 rules:
  `accepted` requires a non-empty `acceptance_basis`; `escalated` requires an
  `EscalationRecordV1` with non-zero iterations and non-empty defects
  (`crates/evidence/src/lib.rs:866-884`).

## 3. Delivery layer (to be extended)

- `crates/delivery/Cargo.toml:10-18` — dependencies are `chrono`, `evidence`,
  `gh`, `identity`, `merge`, `sqlx`, `uuid`; there is no direct `tokio`
  dependency in this crate.
- `crates/delivery/src/lib.rs:37` — `pub const LOCAL_PUBLISH_REPO_ENV: &str =
  "MAMBO_LOCAL_PUBLISH_REPO"`.
- `crates/delivery/src/lib.rs:49-52` — `pub fn load_identity_policy(
  repository_root: &Path) -> Result<IdentityPolicy, String>`.
- `crates/delivery/src/lib.rs:61-78` — `pub fn validate_local_repository(raw:
  Option<&str>) -> Result<PathBuf, String>`.
- `crates/delivery/src/lib.rs:82-93` — `pub struct PublishedExecution {
  request_id: Uuid, branch: String, head_sha: String,
  result_tree_digest: String, reused: bool }`.
- `crates/delivery/src/lib.rs:108-162` — `pub async fn publish_execution(pool:
  &PgPool, repository_root: &Path, publish_repository: &Path, request_id:
  Uuid) -> Result<PublishedExecution, String>`.
- `crates/delivery/src/lib.rs:173-182` — `pub async fn decide_merge(pool:
  &PgPool, repository_root: &Path, publish_repository: &Path, request_id:
  Uuid, now: DateTime<Utc>) -> Result<MergeReport, EngineError>`; it builds
  `Engine::new(...)` **without** enabling the disjoint merge queue.
- `crates/delivery/src/lib.rs:193-202` — `pub async fn
  recorded_merge_verdict(pool: &PgPool, request_id: Uuid) -> Result<Option<
  String>, String>`.

## 4. Engine host and execution convergence (to be extended)

- `crates/orchestration/Cargo.toml:18-33` — dependency direction:
  `delivery` is a direct dependency; `merge` is not (it arrives through
  `delivery` re-exports); `tokio` is declared with `macros`,
  `rt-multi-thread`, and `signal`; `tempfile` is a dev-dependency at `:39`.
- `crates/orchestration/src/workflow.rs:89-101` — `pub struct
  TrustedRuntimeConfig { ..., pub local_publish_repository: Option<PathBuf> }`
  read from `MAMBO_LOCAL_PUBLISH_REPO` at `:113-116`.
- `crates/orchestration/src/engine.rs:47-51` — `pub struct EngineEnv {
  pub runtime: TrustedRuntimeConfig, pub store: ArtifactStore,
  pub telemetry: Arc<Option<Telemetry>> }`.
- `crates/orchestration/src/engine.rs:55-67` — `pub enum DriveOutcome { Done {
  status: RunStatus, step: String }, InProgress { step: String }, Retry {
  error: String } }` (no explicit `Parked` variant; `apply_outcome` maps Retry
  to `RunStateStore::record_failure`).
- `crates/orchestration/src/engine.rs:265-275` — `async fn
  drive_execution_run(env: &EngineEnv, payload: serde_json::Value) ->
  Result<DriveOutcome, String>`; `:278-293` `drive_execution_resume_run`
  (same shape, three resume flavors); `:297-304` `execution_outcome` maps
  `status == "escalated"` to `AwaitingHuman`, everything else (including
  `"converged"`) to `Terminal` with step `execution-<status>`.
- `crates/orchestration/src/execution/wiring.rs:977-984` — `pub struct
  ExecutionDispatchResponse { status: String, envelope: serde_json::Value,
  evidence_seq: i64, evidence_hash: String }`; `status` is `"converged"`,
  `"escalated"`, or a refusal (`:990-1118`, `:1180-1192`, `:1562-1574`,
  `:1772-1784`).
- `crates/orchestration/src/engine.rs:312-337` — `async fn
  drive_program_dispatch(env, run_state, payload)` calls
  `program_dispatch::driver::dispatch_once(...)` with
  `env.runtime.local_publish_repository.as_deref()`.
- `crates/orchestration/src/engine.rs:382-411` — `async fn apply_outcome(...)`
  is the single transition point from `DriveOutcome` to `RunStateStore`
  (`complete`, `progress`, `record_failure`).
- `crates/orchestration/src/engine.rs:670-720` — `pub async fn run_from_env()
  -> Result<(), String>` builds `EngineEnv` from the trusted environment and
  runs the loop; writer database URL comes from
  `FACTORY_WRITER_DATABASE_URL` (`:122-125`, `:323-325`).
- `crates/run-state/src/lib.rs:170-174` — `pub enum RunStateStore { Memory(
  MemoryRuns), Postgres(PgPool) }`; `:342-363` `complete`; `:519-570` `park`
  (a terminal row is never reopened).

## 5. Program-dispatch driver (to be extended)

- `crates/orchestration/src/program_dispatch/driver.rs:145-175` — `pub async
  fn program_dispatch_step_with_autonomy(pool, artifacts, program_id,
  repository_root: Option<&Path>, local_publish_repository: Option<&Path>) ->
  Result<ProgramDispatchStep, String>`; holds the program advisory lock and
  calls `program_dispatch_step_locked`.
- `crates/orchestration/src/program_dispatch/driver.rs:98-121` — `pub struct
  ProgramDispatchStep { state, member_id, planning_request_id, submission,
  evidence_seq, execution_submission, detail }`.
- `crates/orchestration/src/program_dispatch/driver.rs:262-379` — `async fn
  await_step(...)`; builds `probe_ids` from the in-flight member plus every
  `MemberStatus::Running { planning_request_id }` in
  `derive_queue_with_limit` (`:321-333`), calls
  `intra_member_progression_probe` per running member (`:334-356`), and
  returns `DispatchState::Await` preserving existing dispatch transitions.
- `crates/orchestration/src/program_dispatch/driver.rs:465-497` —
  `enum DeliveryEligibility { Publish(Uuid), Merge, Nothing }` and
  `fn delivery_eligibility(&ClosureDecision, lineage_merged) ->
  DeliveryEligibility`; `:501-519` `enum MergeStep { Decide(Uuid),
  AwaitRelease { request_id, verdict_digest } }` and `fn merge_step(...)`;
  `:522-536` `async fn first_unmerged_obligation(...)`.
- `crates/orchestration/src/program_dispatch/driver.rs:609-641` — `async fn
  deliver_merge(...)`; its `MergeStep::Decide` branch currently calls
  `delivery::decide_merge` directly with no engine-wide gate and no checkout
  cleanliness precondition.
- `crates/orchestration/src/program_dispatch/driver.rs:689-800` — `async fn
  intra_member_progression_probe(...)`; when a local publish repository is
  supplied it publishes `PublicationParked` takes (`:725-744`) and drives
  `Merge` takes (`:745-758`).
- `crates/orchestration/src/program_dispatch/facts.rs:100-133` —
  `pub struct ProgramDispatchContext { facts, program, target_refs,
  publication, latest_merge_commit, rejected_dispositions,
  revision_candidates, consumed_revision_bases,
  consecutive_revision_rejections, narrated_revision_bases, takes:
  BTreeMap<Uuid, TakeFacts> }`.
- `crates/orchestration/src/program_dispatch/board.rs:132-138` — `pub struct
  TakeFacts { pub position: BoardPosition, pub execution_request_ids:
  Vec<Uuid> }`.
- `crates/orchestration/src/program_dispatch/mod.rs:466-523` — `pub enum
  MemberStatus` including `Running { planning_request_id }`; `:582-640`
  `pub fn derive_queue_with_limit`; `:746-760`
  `derive_with_concurrency`.
- `crates/orchestration/src/execution/closure.rs:122-179` — `pub enum
  ClosureDecision`; `:339-501` `pub fn derive(facts: &PlanFacts) ->
  Result<ClosureDecision, ClosureRefusal>`.
- `crates/orchestration/src/autonomy/mod.rs:463-481` — the existing pattern
  for reading `publication_records` directly (keeps the crate dependency
  direction intact): `SELECT result_tree_digest FROM publication_records
  WHERE request_id = $1::uuid`.
- `crates/gh/src/persistence.rs:319-359` — `pub struct PublicationLedger`;
  `:351-359` `pub async fn get(&self, request_id: Uuid) -> Result<Option<
  PublicationRecord>, GhStoreError>`; `:62-82` `PublicationTarget`; `:89-99`
  `PublicationRecord`.

## 6. Tokio feature availability (verified by cargo tree)

`cargo tree -p orchestration -e features -i tokio --offline` at the base
commit reports these enabled tokio features for `orchestration`'s unified
dependency graph: `bytes`, `default`, `fs`, `io-util`, `libc`, `macros`, `mio`,
`net`, `process`, `rt`, `rt-multi-thread`, `signal`, `signal-hook-registry`,
`socket2`, `sync`, `time`, `tokio-macros`.

Consequences:

- `tokio::sync::Mutex` (feature `sync`) is available to
  `crates/orchestration` without adding a new dependency or changing
  `Cargo.toml`.
- `tokio::time::sleep` (feature `time`) is available to
  `crates/orchestration` for the fixed 2-second transient backoff.
- `crates/delivery` does not depend on `tokio` (`crates/delivery/Cargo.toml:10-18`);
  the async gate therefore belongs in `crates/orchestration/src/engine.rs`
  (the `mambo-engine` host), not in `delivery`.

## 7. Frozen contracts, locked files, and scope conflicts

- `.lockedfiles:5-18` enumerates the frozen globs. The deliverable paths for
  this ticket are:
  - `crates/delivery/src/lib.rs`
  - `crates/orchestration/src/engine.rs`
  - `crates/orchestration/src/program_dispatch/driver.rs`
  - `docs/reports/MAMBO-4754-01-verified-facts.md`
  None matches a locked glob. No schema, ADR, policy, workflow, CI, or
  `AGENTS.md` file is edited by this ticket.
- No frozen contract conflict was found. The planned deterministic-failure
  record uses only existing `evidence-envelope.v2` fields
  (`outcome.status = escalated`, `outcome.escalation = EscalationRecordV1`,
  `outcome.measures` with `merge.`-prefixed keys) and existing
  `contracts`/`evidence` constructors, so `contracts/schemas/**` and
  `contracts/tests/**` stay untouched.
- The existing `unmerged_merge_obligations` reader
  (`crates/orchestration/src/program_dispatch/facts.rs:1216-1235`) checks only
  `merge.event=performed`; this ticket adds the terminal
  `merge.decision=hold-for-human` (and parked-failure) skip in the new
  program-dispatch recovery seam rather than editing the frozen merge-record
  contract or the existing reader.

No escalation is required; this report records no frozen-surface edit.
