# MAMBO-4757-01 — Phase-0 verified facts (merge helper slice)

**Ticket:** MAMBO-4757-01-MERGEHELPER — reusable merge helper and plain-text
`RESULT` summaries (slice of MAMBO-4757-01, `docs/tickets/autonomous-delivery/MAMBO-4757-01.md`).
**Verified against:** base commit `f2d6838375a7aa7811ef244a62c9fc9b72bb6daa`
(`docs(tickets): clarify acceptance authority and pinned ref in MAMBO-4757-01`,
2026-12-31). Every `file:line` below is a base-tree line unless marked otherwise.
**Verification method:** direct reading of the cited files at the base commit
plus `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
and `cargo test --workspace` from `crates/` over the finished tree. This report
is authored before the production edits it justifies and committed with them.

## 1. Scope of this slice

Deliverable paths named by the slice ticket:

- `crates/mambo-cli/src/merge.rs` — reusable blocking merge helper
  (`merge_run_blocking`, `MergeRunOutcome` / `MergeRunRefusal`) and the
  plain-text terminal `RESULT:` summary for the three merge outcomes.
- `crates/mambo-cli/tests/merge_result_summary.rs` — integration tests for the
  `RESULT:` summary formatting and the helper's pure outcome/JSON projections.
- `docs/reports/MAMBO-4757-01-verified-facts.md` — this record.

The remaining six target files of the parent ticket are **not modified in this
slice**; their base-tree facts are recorded in §2 so the follow-on slices build
against verified line numbers. Two blast-radius edits outside the slice
deliverable list are required by the slice's own seams and are recorded in §5:
`crates/delivery/src/lib.rs` (consume `delivery::decide_merge` with the default
disjoint merge queue enabled) and `crates/merge/src/engine.rs` (read-only
accessor used to prove that wiring).

## 2. The seven target files of MAMBO-4757-01

### 2.1 `crates/orchestration/src/engine.rs` (cited, unmodified in this slice)

- `:48-52` — `pub struct EngineEnv { runtime: TrustedRuntimeConfig, store:
  ArtifactStore, telemetry: Arc<Option<Telemetry>> }`.
- `:56-67` — `pub enum DriveOutcome { Done, InProgress, Retry }` plus helper
  constructors; `:175-230` `run_auto_merge_with_retry` implements the bounded
  retry policy (deterministic failure parks with zero retries; transient
  failure retries at most `TRANSIENT_MERGE_RETRY_LIMIT`; a hold stays
  untouched). `:326-355` `auto_merge_take` serializes main-touching attempts
  behind `engine_merge_gate()` and calls `delivery::delivery_auto_merge_once`.
- `:369-407` — `auto_merge_after_execution`: returns `base` when
  `local_publish_repository` is `None` (`:374-376`); otherwise connects to
  the writer DB and calls `auto_merge_take`. It does **not** call
  `delivery::publish_execution` first, and does **not** refresh checkout
  mirrors or enqueue the next slice after a merge — the gaps §2.1 of the
  parent ticket closes.
- `:552-592` — `drive_execution_run` / `drive_execution_resume_run` call
  `auto_merge_after_execution` only when `response.status == "converged"`
  (`:562-566`, `:587-591`).
- `:611-641` — `drive_program_dispatch` threads
  `env.runtime.local_publish_repository.as_deref()` into
  `program_dispatch::driver::dispatch_once` and enqueues returned
  submissions through `run_state.enqueue`.
- `:1750-1772` — existing test fixture pattern: `EngineEnv` with
  `local_publish_repository: None` and a lazy `PgPool`, proving the
  unconfigured path is a clean no-op.
- `crates/orchestration/src/workflow.rs:87-118` — `TrustedRuntimeConfig` carries
  `checkout_root` (`MAMBO_CHECKOUT_ROOT`, `:109`), `repository_root`
  (`MAMBO_REPOSITORY_ROOT`, `:110`), and `local_publish_repository`
  (`MAMBO_LOCAL_PUBLISH_REPO`, `:113-116`).

### 2.2 `crates/orchestration/src/autonomy/mod.rs` (cited, unmodified in this slice)

- `:861-885` — `plan_autonomy_step` reads the plan tier and returns
  `AutonomyStep::AwaitingHuman` for `HumanApprovalRequired` (T3), then holds a
  per-plan advisory transaction lock around `plan_autonomy_step_locked`.
- `:887-943` — `plan_autonomy_step_locked` derives the next member via
  `closure::derive`; reconciles an existing reserved dispatch approval or
  mints one through `approve_plan_inner(..., POLICY_PRINCIPAL, false, None)`
  (`:903-918`), then prepares the deterministic member dispatch. This is the
  existing `policy/risk-tiers-v0` plan-approval path the parent ticket reuses;
  `crates/policy/src/lib.rs:19` defines `POLICY_PRINCIPAL`.
- `:953-999` — `drive_pending_terminal`: the server-side autonomy entry that
  returns `Some(ExecutionRequest)` only for `AutonomyStep::Dispatch`, and
  `None` for `AwaitingHuman` (T3) or any parked outcome.
- `:463-482` — existing direct read of `publication_records`
  (`SELECT result_tree_digest FROM publication_records WHERE request_id =
  $1::uuid`) that keeps the crate dependency direction intact.

### 2.3 `crates/mambo-cli/src/merge.rs` (modified in this slice)

- `:1-12` — module contract: a thin operator surface over `merge::Engine`;
  default form decides and acts, `--dry-run` only evaluates.
- `:25-47` — `Prerequisites` / `prerequisites()` resolves
  `FACTORY_WRITER_DATABASE_URL`, the repository root via
  `identity_check::repository_root`, and the local publication target via
  `validate_local_repository`.
- `:53-77` — `with_engine`: blocking runtime, fresh pool, and the current
  default-on disjoint merge queue parse
  (`MAMBO_MERGE_QUEUE_DISJOINT`, `trim() != "0"`, default `true`, `:65-69`).
- `:87-110` — `merge_command`: `--dry-run` calls `engine.evaluate`, otherwise
  `engine.decide`; this is the path the reusable helper replaces.
- `:112-149` — `merge_approve_command` is the **human-only** override
  (`approve_and_merge`); the new helper must not call, wrap, or synthesize it.
- `:305-324` — `verdict_json`: the frozen verdict projection reused by the
  `--json` documents.
- `:326-355` — `emit_dry_run` (verdict preview, no recording; unchanged).
- `:357-385` — `print_verdict`.
- `:387-454` — `emit_report`: the `--json` document (`:388-415`, schema to
  preserve) and the plain-text report (`:416-453`) that gains the terminal
  `RESULT:` line. The three existing branches are merged (`:419-441`),
  post-verdict execution refusal (`:442-445`), and held-for-human (`:446-452`).
- `crates/mambo-cli/src/lib.rs:1094-1109` — CLI dispatch: `merge approve` /
  `review` / `revert` / `status` and `merge::merge_command(...)`.
- `crates/mambo-cli/src/lib.rs:4588-4620` — the `publish_run_blocking` /
  `PublishRunOutcome` / `PublishRunError` pattern the reusable merge helper
  mirrors (`:4614` signature; readers at
  `crates/mcp-operator/src/writes.rs:1019-1044` wrap it in
  `tokio::task::spawn_blocking`).

### 2.4 `crates/mcp-operator/src/governance.rs` (cited, unmodified in this slice)

- `:28` — `VERB_POLICY_SCHEMA_VERSION = "operator-verbs.v1"`.
- `:32` — `PUBLISH_RUN_REAL_VERB = "publish_run_real"` (the separate policy
  verb for `dry_run = false`).
- `:40-65` — `Tier { Agent, Human }`, `as_str`, `meets`.
- `:69-101` — `OperatorPrincipal` and `parse_principal` (`operator/*` ⇒ Human,
  `operator-agent/*` ⇒ Agent).
- `:109-135` — `VerbRule`, `AgentCeilings` (`allow_real_publish` at `:126`),
  `VerbPolicy`.
- `:141-246` — fail-closed `VerbPolicy::load` / `from_toml_str`;
  `:246` `rule(verb)` refuses an unknown verb.
- `:501-533` — shipped-policy tests; `:527` asserts `publish_run_real` and
  `kill_run` are two-keyed at the base tree (the parent ticket changes
  `publish_run_real`, not `kill_run`).

### 2.5 `crates/mcp-operator/src/lib.rs` (cited, unmodified in this slice)

- `:115-124` — `Operator` owns the read pool plus an optional `WriteSurface`.
- `:187-241` — `from_env`: resolves the checkout root, loads
  `config/operator-verbs.v1.toml` (`:228`) and `config/identity.v1.toml`
  (`:229`), requires a typed principal and writer URL, and captures
  `MAMBO_LOCAL_PUBLISH_REPO` (`:237`).
- `:361-745` — `catalog()`: nine read tools plus governed write tools;
  `publish_run` is registered at `:698-717`, `kill_run` at `:719-742`.
- `:806-829` — test fixtures pin the read/write tool name sets
  (`READ_TOOLS` 9, `WRITE_TOOLS` 9); `:832-...`
  `catalog_serves_seventeen_tools_with_schemas_and_honest_annotations` pins
  the count (the follow-on slice adds `merge_run` and updates this fixture).

### 2.6 `crates/mcp-operator/src/writes.rs` (cited, unmodified in this slice)

- `:60-84` — `WriteConfig` (`writer_url`, `local_publish_repository`,
  `verb_policy_path`, `identity_policy_path`, `checkout_root`, …).
- `:119-169` — `Governed` and its audit helpers: `record` inserts into
  `operator_action_records` through `operator_actions::record_attempt`
  (`:131-143`); `refuse` records a refusal (`:146-153`); `accept` records an
  acceptance and decorates the response with `verb`, `principal`,
  `audit_recorded` (`:157-168`).
- `:240-330` — `Operator::govern`: fail-closed policy load on every attempt,
  verb-rule lookup, tier check, and the confirm-token path.
- `:980-1065` — `publish_run`: `dry_run` defaults to `true`; `dry_run = false`
  routes to the separate `PUBLISH_RUN_REAL_VERB` (`:984-990`); agent
  `allow_real_publish` ceiling (`:1003-1014`); shared blocking publish through
  `spawn_blocking` (`:1019-1044`); success accepts and refusal records
  (`:1054-1065`).

### 2.7 `config/operator-verbs.v1.toml` (cited, unmodified in this slice)

- `:15` — `schema_version = "operator-verbs.v1"`.
- `:51-53` — `[verbs.publish_run]` `min_tier = "agent"`, `confirm = false`.
- `:56-58` — `[verbs.publish_run_real]` `min_tier = "human"`,
  `confirm = true` (the follow-on slice changes this to `agent`/`false`).
- `:60-62` — `[verbs.kill_run]` `min_tier = "human"`, `confirm = true`
  (stays human-tier).
- `:71-80` — `[agent_ceilings]` with `allow_real_publish = true` (`:80`).
- There is no `[verbs.merge_run]` entry at the base tree.

## 3. Consumed seams and exact shapes

- `crates/delivery/src/lib.rs:191-200` — `pub async fn decide_merge(pool:
  &PgPool, repository_root: &Path, publish_repository: &Path, request_id:
  Uuid, now: DateTime<Utc>) -> Result<MergeReport, EngineError>`. At the base
  tree it builds `Engine::new(...)` **without** enabling the disjoint merge
  queue — the same fact MAMBO-4754-01 recorded. The parent ticket's helper
  seam requires that default-on queue, so this slice makes `decide_merge`
  enable it (see §5).
- `crates/delivery/src/lib.rs:37-45` — `MERGE_QUEUE_DISJOINT_ENV =
  "MAMBO_MERGE_QUEUE_DISJOINT"`; `:222-236`
  `disjoint_merge_queue_enabled` / `disjoint_merge_queue_enabled_from`
  (default-on; only exact `0` after trim disables it).
- `crates/delivery/src/lib.rs:513-583` — `delivery_auto_merge_once` already
  applies that default (`:564-567`), showing the intended posture.
- `crates/merge/src/engine.rs:72-88` — `MergeReport { verdict, verdict_seq,
  merged: Option<MergeFacts>, merge_seq, track_record, execution_refusal }`.
- `crates/merge/src/evaluator.rs:29-54` — `MergeDecision { Merge, SampleMerge,
  HoldForHuman }`; `:91-137` `MergeVerdict` (including `unmet`, `reasons`,
  `verdict_digest`, `sampled`, tier/autonomy spellings).
- `crates/merge/src/record.rs:405-422` — `MergeFacts { merge_commit,
  publication_head, target_branch, target, merged_tree,
  result_tree_digest, changed_paths, redeploy_obligations }`.
- `crates/merge/src/engine.rs:369-377` — a hold verdict is `Ok(MergeReport)`
  with `merged: None`, `execution_refusal: None`; `:428-467` a post-verdict
  base-drift refusal is `Ok(MergeReport)` with `merged: None` and
  `execution_refusal: Some(detail)`.
- `crates/merge/src/engine.rs:41-58` — `EngineError { Refused, Failed,
  NotFound }`; `Display` prefixes `merge refused:` / `merge failed:`.
- `crates/delivery/src/lib.rs:454-471` — `auto_merge_outcome_from_report`
  confirms the report shapes the helper classifies (hold / refusal / merge).

## 4. Config and test-fixture assumptions

- `config/merge-bars.v1.toml` is read-only in this ticket (and the parent
  ticket's §4 lists it out of scope): `target_branch = "main"`, every cell at
  most `sampled`, no cell grants `auto`, T3 hard-pinned `mandatory` in code.
  The helper never re-implements or parses these bars; the engine owns them.
- `config/identity.v1.toml` is read-only: `operator/mario-guerra` is the
  accountable human and `operator-agent/antigravity` the foreman agent.
- Environment assumptions for the blocking helper (same as
  `publish_run_blocking`): the writer URL is `FACTORY_WRITER_DATABASE_URL`
  (`crates/mambo-cli/src/lib.rs:89`), the local publication target is
  `MAMBO_LOCAL_PUBLISH_REPO` (`crates/delivery/src/lib.rs:49-51`), and the
  repository root comes from `git rev-parse --show-toplevel`
  (`crates/mambo-cli/src/identity_check.rs:31-47`).
- Existing test fixtures the follow-on slices build on (no new dependency):
  - `crates/merge/tests/merge_postgres.rs:1-16,491-…` — disposable
    PostgreSQL via `MAMBO_TEST_ADMIN_DATABASE_URL` /
    `MAMBO_TEST_MIGRATE_DATABASE_URL` / `MAMBO_TEST_WRITER_DATABASE_URL` plus
    a local bare Git repository as the publication target (all `#[ignore]`d
    when the database is absent).
  - `crates/mambo-cli/tests/runs_cli.rs:1-10,55-160` — the scratch-database
    harness (`ensure_not_factory`, `retarget`, `guarded_url`,
    `with_seeded_scratch_db`) the CLI integration tests follow.
  - `crates/orchestration/src/engine.rs:1750-1772` — lazy-pool `EngineEnv`
    fixture for the unconfigured local target.
  - `crates/mcp-operator/tests/mcp_writes_postgres.rs:331` — audit assertions
    read `operator_action_records` directly.
- This slice's new tests in `crates/mambo-cli/tests/merge_result_summary.rs`
  are offline: they exercise the public rendering seams
  (`merge_report_text`, `merge_report_json`, `merge_result_line`,
  `merge_refusal_line`, `merge_run_outcome_json`, `merge_outcome_from_report`)
  with constructed `MergeReport` values, the refused CLI path by spawning the
  built binary without a writer URL, and `delivery::decide_merge_engine` with
  a lazy pool (engine construction loads `config/merge-bars.v1.toml` and
  never opens a connection). No database or network is needed.

## 5. Frozen contracts, locked files, and escalation

- `.lockedfiles:5-18` globs were checked against every path this slice
  creates or edits: `crates/mambo-cli/src/merge.rs`,
  `crates/mambo-cli/tests/merge_result_summary.rs`,
  `docs/reports/MAMBO-4757-01-verified-facts.md`, and the two blast-radius
  files `crates/delivery/src/lib.rs` and `crates/merge/src/engine.rs`. None
  matches `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
  `docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
  `docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
  `.github/workflows/*`, `infra/plane-b/*`, `.lockedfiles`, `.gitignore`, or
  `AGENTS.md`.
- **No frozen-contract change**: the `--json` merge document keeps its exact
  keys (`verdict`, `verdict_seq`, `merge_seq`, `execution_refusal`, `merged`,
  `track_record`); the `RESULT:` summary is plain-text only. The new helper's
  outcome JSON is a new document, not a change to `evidence-envelope.v2` or
  any `contracts/` schema.
- **No new dependency**: `mambo-cli` already depends on `delivery`, `merge`,
  `serde_json`, `sqlx`, `tokio`, `uuid` (`crates/mambo-cli/Cargo.toml:24-51`).
- **Blast-radius seam edits (necessary, not opportunistic):**
  1. `crates/delivery/src/lib.rs` — `decide_merge` gains the default-on
     disjoint merge queue (`with_disjoint_merge_queue(disjoint_merge_queue_enabled())`)
     so the helper's required "via `delivery::decide_merge` with the default
     disjoint queue" cannot regress the CLI's current behavior (the base
     `with_engine` already enables the queue by default). Delivery's
     `decide_merge` has no other callers at the base tree.
  2. `crates/merge/src/engine.rs` — a read-only
     `Engine::disjoint_merge_queue()` accessor so the helper integration test can prove
     the wiring above without a database.
  Neither is a locked path, a schema, or a new dependency; the parent
  ticket's out-of-scope list does not name either file.
- **Escalation conflict:** none. No locked file, frozen contract, or
  new-dependency conflict exists for this slice; implementation proceeds.

## 6. Verified-facts → implementation trace (this slice)

| Ticket requirement | Where it lands | Where it is proven |
| --- | --- | --- |
| reusable blocking merge helper over `delivery::decide_merge`, default disjoint queue, `Merged \| HeldForHuman \| Refused` | `crates/mambo-cli/src/merge.rs` (`merge_run_blocking`, `MergeRunOutcome`, `MergeRunRefusal`, `merge_outcome_from_report`) | `tests/merge_result_summary.rs::outcome_classification_reports_merged_held_and_refused_without_approving`; `tests/merge_result_summary.rs::delivery_decide_merge_engine_wires_the_default_disjoint_queue` |
| helper cannot invoke/expose/synthesize `merge approve` | `crates/mambo-cli/src/merge.rs` helper surface has no approve call or parameter | `tests/merge_result_summary.rs` held outcome test: a `HoldForHuman` report classifies to `HeldForHuman` and never to a merge |
| plain-text terminal `RESULT:` line for all three outcomes | `merge_result_line`, `merge_refusal_line`, `merge_report_text`; `emit_report` prints it last | `tests/merge_result_summary.rs` summary tests (exact text, blank-line separation, single line, nothing after) |
| `--json` schema preserved and free of `RESULT:` | `merge_report_json` reused by `emit_report --json` | `tests/merge_result_summary.rs` JSON schema tests |
| `RESULT: NOT MERGED (<reason>)` on refusal | `merge_refusal_line` + `merge_command` refusal path | `tests/merge_result_summary.rs` refusal-line tests |
| verified-facts report with seven target files | this document §2 | direct citations above |
