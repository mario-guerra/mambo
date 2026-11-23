# SALSA-2-11 Exit Report — Execution workflow: code → review → fix → test, digest-after-verify

- **Ticket:** docs/tickets/phase-2/SALSA-2-11-execution-workflow.md (including binding
  amendments N7 E-01…E-06 and N7a)
- **Approved plan:** sha256:f49debd3a2dbdf7330e69e41ca1bd02c25ba85faad7ea6f24efbdd3b528ca163
  (on-chain seq 54); decomposition sha256:a8e9a59abb32b091bb2b088cc1e5374d30bbee05c132cd83d82971a2db3bcf45
- **Branch:** build/salsa-2-11 (off main c9ea13a), one commit
- **Escalations:** none. Every Phase-0 gate resolved against existing code; no frozen
  contract, locked file, or schema needed modification.

## Phase-0 recon gate results

| Gate | Resolution |
|---|---|
| Durable execution identity | `ExecutionWorkflow` is keyed by `request_id`; the handler rejects any payload whose `request_id` differs from `ctx.key()`. One identity flows into operation rows, claims, evidence, and the consumer key. |
| Post-PASS result-tree export feasibility | The merged runner's test path owns the quiesced workspace until cleanup; a post-PASS/pre-cleanup export hook fit without any stage-contract change (test.v0.json `expected_outputs` names `test-report.v1`; the result tree is an additional runner-level artifact, surfaced in evidence stage records and measures, not a contract output mutation). |
| Canonical archive bytes | `git archive --format=tar <HEAD>` via a new `gitops::export_archive` — committed tree only, no `.git`, no runner-owned directories, no filesystem metadata. CAS SHA-256 of those bytes is the result-tree digest; never a Git object id. |
| Evidence read by planning request id | `evidence::get_by_request_id` (ORDER BY seq) suffices; admission reads the planning terminal record through it. |
| Runner adapters publicly constructible | `PlaneAStageSandbox`, `DockerExecSupervisor`, `GatewayFacadeAccess`, `run_execution_stage` are public; `sandbox::load_config` required a direct `sandbox` workspace-crate dependency (stage-runner does not re-export it). |
| N7a `tickets.v1` member selection | Level-1 `# <PARENT>-<SUFFIX>: ` boundary parser implemented exactly as ruled; fails closed on zero members, duplicate IDs, out-of-range index, malformed preamble. |

## What was built, per FR

| FR | Implementation | Evidence |
|---|---|---|
| FR1 Approved-ticket admission | `orchestration/src/execution/admission.rs`: digest-asserting `consume_verified` with consumer key `execution:{request_id}:{planning_request_id}:{ticket_index}:{asserted_plan_digest}`; converged planning outcome required; `asserted_plan_digest` + `decomposition_digest` must appear in planning stage artifacts; N7a member selection + ticket digest; sole-target `repo@pinned-ref` binding; admission triple recorded as evidence measures; any failure is terminal without dispatch (escalated envelope, gate `admission`, T3). `admit()` returns the durable consumption narration so `consumed_at` is replay-stable. | orchestration lib tests (admission suite); engine test `admission_refusal_appends_escalated_envelope_without_dispatch` |
| FR2 One-ticket workflow | `ExecutionRequest { ticket_index, … }` executes exactly the selected member; no sibling iteration exists anywhere in the engine. | machine/engine tests |
| FR3 Deterministic test command | `execution/test_commands.rs` + `config/test-commands.v1.toml`: exact-match repo key (substring before final `@`), fail-closed on missing key/multi-target; serialized `test-command.v1` validated through `stage_runner::adapters::parse_test_command`, CAS-persisted at dispatch, digest claimed (`request:test-command:v1`) and supplied to every test stage. | test_commands + engine tests |
| FR4 Durable execution state | `migrations/0001_execution_state.sql` (+ salsa-cli migrate REGISTRY entry) and `execution/persistence.rs`: `dispatched` row inserted before runner invocation; outputs, verdict, disposition, state transition, and claims committed in ONE transaction; `CleanupFailed` is a completed disposition that escalates. | `cargo test -p orchestration --test execution_state -- --ignored` (5/5); `migration_runner_applies_baselines_and_rejects_drift_atomically` |
| FR5 In-doubt recovery | Replay finding `dispatched`-without-`completed` yields `DispatchState::InDoubt`; the engine appends an escalated terminal envelope naming the operation and never redispatches. | engine test `in_doubt_operation_escalates_and_never_redispatches` |
| FR6 Atomic claims | `execution_claims`: first claim commits; identical triple replays; same-key/different-digest is typed `ClaimError::DigestMismatch`; requests are independent under equal key literals; claims cover stage outputs (`request:{stage}:{artifact}:attempt:{n}`) and `request:result-tree:v1`. The migration grants no UPDATE/DELETE to the writer. | execution_state DB tests incl. `the_writer_role_cannot_rewrite_or_delete_claims` |
| FR7 Workflow routing | `execution/machine.rs` pure routing: code→review; GO→test; HOLD→fix→review; PASS→digest→accepted; FAIL→transformer→fix→review. Loop caps read from frozen `review.v0.json`/`test.v0.json` `verdict_spec.max_loops` (3/2), HOLD and FAIL counted separately; exhaustion emits an escalated envelope with gate, iterations, defects. | machine + engine tests (incl. exhaustion both ways) |
| FR8 Test-failure transformer | `execution/transformer.rs` (E-06): `{"verdict":"HOLD","findings":[…]}` top-level only; per-finding `source: "deterministic-test-transformer"`, `test_report`/`patch` provenance digests nested INSIDE findings; diagnostics from the persisted report. Fix receives only declared inputs; findings artifact claimed as `request:test:findings:attempt:{n}`. | transformer tests; engine test `failed_test_routes_transformed_findings_to_fix` |
| FR9 Digest-after-verify | `stage-runner/src/execution.rs` + `gitops.rs`: post-PASS, pre-cleanup — worktree must be clean outside `.salsa-stage-input`/`.salsa-stage-output` (else terminal Substantive failure); tested `HEAD` exported via `git archive`; CAS-stored as `result-tree.v1` (`application/x-tar`); returned with `test-report.v1`; digest recorded three ways (claim `request:result-tree:v1`, passing test `StageRecord.artifacts`, terminal `outcome.measures` `result-tree.v1=<digest>` + acceptance basis). No claim exists before PASS. | execution_runner tests `test_stage_is_deterministic_with_exit_derived_verdicts`, `passing_test_over_a_dirtied_worktree_fails_closed_without_a_result_tree`; engine test `no_result_tree_claim_before_test_pass` |
| FR10 Mutation lineage | `execution/lineage.rs`: the three-field CAS JSON lineage document, strict validation (digest shape, non-empty reason, predecessor≠successor, `deny_unknown_fields`), `persist_lineage` helper for any future mutating stage. No current stage mutates a finalized tree — the helper plus consistency enforcement is the blessed path. | lineage tests; consistency lineage-chain tests |
| FR11 Evidence | `machine::build_terminal_envelope` builds the single terminal `evidence-envelope.v2` (request_type `execute`) purely from durable rows — byte-identical on replay; appended via `append_idempotent` after durable completion; carries stage records, CAS digests, outcome, economics, and the admission binding triple as measures. Built envelopes pass the evidence store's declared-v2 coded validation and keep the hash chain clean. | salsa-cli DB test `execution_consistency_cli_validates_result_tree_bindings_end_to_end` (real `EvidenceStore::append` + `verify-chain` Clean) |
| FR12 Consistency CLI | `consistency/src/execution.rs` (plain-data checks) + `execution_consistency_command` in salsa-cli, dispatched from `salsa check consistency` by declared schema version + request type before any v0 parse: claim == terminal measure; verifying CAS resolve; digest-before-passing-test flagged; accepted-requires-claim+measure; test-stage artifact binding; successive differing tree digests require valid, correctly-linked lineage (missing/malformed/disconnected all reported). | consistency execution tests (8); CLI DB test (clean pass + missing-claim failure exit) |

## Acceptance criteria

| AC | Status | Evidence |
|---|---|---|
| AC1 durable code→review→fix→test with bounded fix cycles, exhaustion escalates | **Met** | Engine/machine tests: HOLD→fix cycles bounded by frozen max_loops; exhaustion envelopes carry gate/iterations/defects; `ExecutionWorkflow` hosts the loop durably in Restate (single `ctx.run` over an engine whose every step is DB-idempotent). |
| AC2 digest only after PASS; mutation needs lineage; silent mutation flagged by `salsa check consistency` | **Met** | FR9 runner tests (export only on PASS; dirty tree fails closed); engine `no_result_tree_claim_before_test_pass`; consistency + CLI tests flag digest-before-pass, unresolvable CAS, and lineage-less mutation. |
| AC3 durable atomic claims, replay returns claimed digest, mismatch typed fail-closed, tests for both | **Met** | `execution_state.rs` DB-gated: 5/5 (replay, mismatch, atomicity, cross-request independence, DB-enforced immutability). |
| AC4 `test-command.v1` at dispatch, CAS-stored, digest-referenced; a real run's test stage consumes it | **Met (builder scope)** | Resolution/validation/claiming tested; `RunnerStageDriver` feeds the digest to the test stage's declared `test-command` input. Live end-to-end (real sandbox/facade/models) is SALSA-2-15 exit evidence per the ticket's Validation section. |
| AC5 digest-asserting approval consumption before stage one; mismatch terminal fail-closed | **Met** | Admission calls `consume_verified` with the execution consumer key and asserted digest; refusal yields a terminal escalated envelope without dispatch; DB-gated consumption suite 5/5. |
| AC6 per-stage records + terminal envelope; `verify-chain` and `check consistency` pass | **Met** | CLI DB-gated test appends real execute envelopes (stage records + terminal outcome), asserts `verify_chain` Clean over them, and drives the new execution consistency path to a clean exit (and a non-zero exit when the claim is missing). |
| AC7 DoD green; no locked file; no model literals outside config/ | **Met** | Outputs below; diff audit below. |

## Definition-of-done outputs (verbatim, from `crates/`)

```
$ cargo fmt --check
(exit 0, no output)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.52s
(exit 0)

$ cargo test --workspace
(56 suites, exit 0)
aggregate: passed: 351  failed: 0
(baseline on main: 304 passed, 0 failed — +47 new tests, no regressions)

$ cd ../contracts/tests && npm test
71 passed, 0 failed
71 passed, 0 failed
48 passed, 0 failed
5 passed, 0 failed
(baseline 71/71/48/5 — unchanged)
```

## DB-gated outputs (verbatim; env per dispatch brief, disposable `salsa_*` databases)

```
$ cargo test -p orchestration --test execution_state -- --ignored
test the_writer_role_cannot_rewrite_or_delete_claims ... ok
test claims_replay_identically_and_are_scoped_per_request ... ok
test claim_mismatch_aborts_the_whole_completion_transaction ... ok
test duplicate_dispatch_is_in_doubt_then_replays_the_completed_outcome ... ok
test cleanup_failed_completion_replays_as_completed_not_in_doubt ... ok
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.26s

$ cargo test -p orchestration --test consumption -- --ignored
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.35s

$ cargo test -p orchestration --lib -- --ignored
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 55 filtered out; finished in 0.30s

$ cargo test -p approvals --test postgres -- --ignored
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.36s

$ cargo test -p consistency --test three_way_binding -- --ignored
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.26s

$ cargo test -p salsa-cli -- --ignored
test tests::execution_consistency_cli_validates_result_tree_bindings_end_to_end ... ok
(… 9 further pre-existing ignored tests …)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 40 filtered out; finished in 1.39s

$ cargo test -p artifact-store --test postgres -- --ignored
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.29s

$ cargo test -p evidence --test consumption --test disposition -- --ignored
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.41s
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.23s
```

Not run (different infrastructure class, unrelated to this change, untouched by this
diff): `evidence/tests/{postgres,postgres_v1,grants}.rs` and
`consistency/tests/consistency.rs` require `FACTORY_*_DATABASE_URL` pointing at the
SF-1-04 stack (they panic on `FACTORY_MIGRATE_DATABASE_URL … NotPresent`);
`orchestration/tests/live_restate.rs` and the stage-runner/sandbox live suites require
downloaded Restate / Plane A containers — live infra is SALSA-2-15's exit evidence per
the ticket's Validation section.

## Files changed

New: `crates/orchestration/migrations/0001_execution_state.sql`,
`crates/orchestration/src/execution/{mod,admission,machine,engine,persistence,tickets,test_commands,transformer,lineage,wiring}.rs`,
`crates/orchestration/tests/execution_state.rs`, `crates/consistency/src/execution.rs`,
`config/test-commands.v1.toml`, this report.

Modified: `crates/orchestration/src/lib.rs` (ExecutionWorkflow + serve bind),
`crates/orchestration/Cargo.toml` (toml, sandbox — both already locked),
`crates/consistency/{Cargo.toml,src/lib.rs}` (chrono dev-dep — already locked),
`crates/salsa-cli/{Cargo.toml,src/main.rs,src/migrate.rs}` (orchestration+uuid dev-deps;
execution consistency dispatch + command + DB-gated test; migration REGISTRY),
`crates/stage-runner/src/{execution,gitops}.rs` (post-PASS result-tree export),
`crates/stage-runner/tests/execution_runner.rs` (PASS expectations + dirty-worktree test),
`crates/Cargo.lock` (dependency-edge entries only; zero new external packages).

## Diff audit

- `git diff --name-only` + untracked: all listed above; **no `.lockedfiles` match, no
  `contracts/stages/*`, no frozen schema, no `.tmp/` or `research/`**.
- Cargo.lock delta: 44 lines, only edges (`chrono`, `sandbox`, `toml`, `orchestration`,
  `uuid`) between already-locked workspace members — "Permitted new dependencies: None"
  honored.
- Model-name literals: none outside `config/` (test fakes use `fake-model`).

## Judgment calls (documented, none contradict the plan)

1. **Single `ctx.run` durability model.** `ExecutionWorkflow.execute` wraps one
   `ctx.run("execution")` around the whole engine run instead of journaling per stage:
   every engine step is already idempotent against the factory database (durable
   consumption, dispatch-before-invoke rows, immutable claims, `append_idempotent`), so
   a replayed `ctx.run` resumes exactly, and the envelope is rebuilt byte-identical from
   durable rows. Finer-grained journaling would duplicate the DB guarantees.
2. **`admit()` returns the consumption narration** so the envelope's consumption leg
   uses the durable `consumed_at` (append-or-return), keeping terminal bytes
   replay-stable.
3. **Attempt-qualified claim keys** (`request:{stage}:{artifact}:attempt:{n}`) for stage
   outputs; the ratified literal `request:result-tree:v1` stays attempt-free as the
   request-final binding.
4. **Admission refusal envelope**: escalated, gate `admission`, `RiskTier::T3`
   (fail-closed ceiling for an unauthorized execution attempt), defect
   `admission-refused: {reason}`.
5. **Lineage helper is intentionally unused by the happy path** — no current stage
   mutates a finalized tree; FR10 ships the blessed persist/validate path and the
   consistency leg enforces it. The `LineageDocument` shape is mirrored in
   `consistency` to keep the crate dependency-free of orchestration at build time
   (orchestration is already its dev-dependency for tests).
6. **Checkout derivation**: target workspace = `SALSA_CHECKOUT_ROOT` joined with the
   repo-key path segments; facade bind defaults to `127.0.0.1:0`; container visibility
   of the facade is SALSA-2-15 live-infra scope. New env knobs
   (`SALSA_TEST_COMMANDS_PATH`, `SALSA_PLANE_A_CONFIG_PATH`,
   `SALSA_EXECUTION_WORKSPACE_ROOT`, `SALSA_EXECUTION_FACADE_BIND`) default to repo
   config paths.
7. **Test stage gets a no-op facade** (`register()` fails closed); the runner never
   registers a facade for deterministic stages, preserving the zero-token test
   environment the runner tests assert.
8. **Dispatch inputs** follow the merged runner's contract validation: extra declared
   artifacts (e.g. the transformed findings for fix) travel as runner aux files under
   the declared input names; no undeclared `test-report` input ever reaches fix (E-06).
