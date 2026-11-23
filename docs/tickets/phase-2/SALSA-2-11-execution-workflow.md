# SALSA-2-11: Execution workflow: code → review → fix → test, digest-after-verify

**Sprint:** 2 · **Priority:** P0 · **Effort:** L · **Status:** MERGED (plan approved seq 54, digest sha256:f49debd3…; built, reviewed, and merged to main — commit 1f289d7, merge 3a3634d)
**Dispatch mode:** factory planning run (not direct).

## 1. Overview

Phase 2's mission sentence — ticket → bounded coding agent → adversarial
review → fix → test — has, as of SALSA-2-10, every *stage* mechanism
merged but no *composition*: the stage runner executes exactly one stage
and returns typed outputs; nothing sequences stages, carries review
defects into fix, bounds the fix loop, appends execution evidence, or
decides when the result tree's digest is final. This ticket builds that
composition: a durable execution workflow that drives
`code → review → fix → test` over the merged runner, enforcing
**digest-after-verify** (defect 4) and the durable idempotency claim
deferred by E-SALSA-2-10-04.

The workflow ends at a verified, digest-final, CAS-resident result tree
with a complete evidence trail. Opening the draft PR from that result is
SALSA-2-13; running the whole loop on a real factory ticket is
SALSA-2-15.

## 2. Technical

### Verified facts (sources read 2026-11-22, main @ 213a384 + 2-10/2-12 merges)

- `crates/stage-runner/src/execution.rs` (SALSA-2-10, merged): runs one
  execution stage agent-in-workspace — launch sandbox, register facade
  session, run agent, wait/quiesce under a single absolute deadline,
  export `git bundle` + diff to CAS, destroy, revoke. Typed per-stage
  adapters in `adapters.rs` (code/review/fix/test); bundle verify +
  materialize in `gitops.rs`. The runner makes **no cross-run idempotency
  claims** (explicit 2-10 non-goal).
- `contracts/stages/{code,review,fix,test}.v0.json` (SALSA-2-02, merged;
  not locked): typed stage contracts. `test.v0.json` `inputs` includes
  `test-command.v1` (`{"argv": […], "cwd": "…"}`, argv executed without
  shell interpolation) — added by 2-10 per E-SALSA-2-10-01; the runner
  fail-closes when it is absent or malformed; **no producer exists yet**.
- `config/routing.v2.toml` carries `routes.code`, `routes.fix`,
  `routes.review` (review model structurally distinct from code/fix per
  the review contract's different-model independence); `test` has no
  route by design — deterministic command, fail-closed lookup.
- `crates/approvals` (SALSA-2-05, merged): reserve/consume/revoke state
  machine over an atomic CAS row; `consume(approval_id, consumer_key)`
  today records the consumer but not the digest it acts on. SALSA-2-08
  (planned, pre-requisite) makes consumption **digest-asserting**:
  consumption fails closed unless the presented digest equals the
  reserved `approved_digest` and resolves in the CAS.
- `crates/orchestration` hosts the planning workflow on Restate
  (`PlanWorkflow`, journaled steps, `planning-endpoint` binary; intake
  initiates at admission per SALSA-2-12). The execution workflow is a
  sibling durable workflow, same platform and evidence discipline.
- Evidence: envelope v1 (SALSA-2-01), hash-chained store
  (`crates/evidence`), per-stage `StageRecord`s with digested artifacts;
  `salsa check consistency` is the cross-store checker.

### Binding architect rulings carried into this ticket

- **E-SALSA-2-10-04 (idempotency).** This ticket MUST deliver the durable
  idempotency binding: an **atomic claim operation** mapping
  `{idempotency_key → artifact digest}` such that a replayed step
  observes its prior claim and returns the already-claimed digest, and a
  claim attempt with the same key but differing bytes is a **typed
  mismatch failure, fail-closed** — never a silent overwrite. Claims are
  workflow-composition state (durable, not in-memory).
- **E-SALSA-2-10-01 (test command).** This ticket MUST produce the
  `test-command.v1` input artifact at **dispatch time**: the command is
  derived from the ticket/request (not invented by any model mid-loop),
  stored in CAS, and referenced by digest in the test stage's inputs.
- **Defect 4 (digest-after-verify, ratified resolution).** The result
  tree is digested **only after verification (test) completes**; the
  digest recorded in evidence is the digest of the tree the reviewer and
  the PR will see. Any later stage that touches the tree must re-digest
  and append the new digest **with lineage** to the old one; silent
  mutation after digest is a consistency-check failure.

**N7 — Binding architect resolutions (amendment 1, 2026-11-23).** The
first planning run (request `01a205c0-39b6-7312-8f8b-bb0f7082e3ad`,
evidence seq 51) correctly escalated six open design questions
(E-SALSA-2-11-01 … 06). The following resolutions are binding; the plan
and builder must implement them exactly and must not reopen them.

- **E-SALSA-2-11-01 (evidence representation for final digest, lineage,
  silent-mutation detection).** No frozen-schema change: envelope-v2
  stage `artifacts[]` entries are opaque CAS digests and are sufficient.
  (1) The final result-tree digest is recorded three ways: as a durable
  idempotency claim under key `request:result-tree:v1` (N3), as an
  artifact digest on the passing test stage's `StageRecord`, and named in
  the terminal envelope's outcome basis. (2) Post-finalization re-digest
  lineage is a CAS-persisted JSON lineage document
  (`{"predecessor_digest", "successor_digest", "reason"}`) whose digest
  is appended to the mutating stage's `artifacts[]` — a CAS artifact, not
  a new schema. (3) Silent-mutation detection: extend `crates/consistency`
  with an execution leg — for each completed execution request, the
  claimed final digest must equal the terminal-evidence digest and
  resolve in the CAS; a differing digest without a lineage document is a
  check failure. Wire into `salsa check consistency`. Builder is granted
  `crates/consistency/src` and `crates/salsa-cli/src` for this.
- **E-SALSA-2-11-02 (persistence owner).** Orchestration owns execution
  state. Migration `crates/orchestration/migrations/0001_execution_state.sql`
  creates `execution_operations` and `execution_claims`; registered in
  the salsa-cli migrate REGISTRY (precedent: artifact-store `0002`,
  SALSA-2-19). Builder is granted `crates/salsa-cli/src/migrate.rs` for
  registration.
- **E-SALSA-2-11-03 (approved-plan-to-ticket binding).** The execution
  request carries `{planning_request_id, approval_id,
  asserted_plan_digest, decomposition_digest, ticket_index}`. Admission:
  (1) `consume_verified` proves approval → plan bytes; (2) load the
  planning request's terminal evidence record via the existing evidence
  read API, require `converged`, and require both `asserted_plan_digest`
  and `decomposition_digest` to appear among that record's stage artifact
  digests; (3) fetch the decomposition from CAS, parse `tickets.v1`,
  select `ticket_index` (out-of-range = fail closed), compute the
  selected ticket's content digest, and record
  `{decomposition_digest, ticket_index, ticket_digest}` in execution
  evidence. A caller-supplied ticket digest is never authority — the
  ticket is always derived from the consumed plan's sibling decomposition
  artifact. One execution run executes exactly one ticket; sibling
  tickets are separate runs.
- **E-SALSA-2-11-04 (test-command source of truth).** A new
  `config/test-commands.v1.toml` registry: exact-match key = target repo
  (as carried in the request envelope's `target_refs`), value =
  `{argv, cwd}`. Resolution is a deterministic exact-key lookup — no
  fallbacks, no precedence chains, no convention probing; absent,
  duplicate, or malformed entries fail closed before dispatch. The
  resolved command serializes to `test-command.v1` `{argv, cwd}`, is
  validated with `adapters::parse_test_command`, and is CAS-persisted at
  dispatch. No model ever selects or edits the command. This config
  addition is authorized.
- **E-SALSA-2-11-05 (durable operation boundary and crash recovery;
  fail-closed in-doubt).** Operation identity `(request_id, stage_name,
  attempt)` is inserted into `execution_operations` (state `dispatched`)
  and committed **before** the runner is invoked. Completion is a single
  transaction that records the store-returned artifact digests and the
  associated claims and moves the row to `completed`. Evidence append
  follows and is idempotent (2-08 append-or-return under chain-head
  lock). Crash-window behavior: (a) before the pre-dispatch insert —
  replay re-runs admission; nothing was dispatched; safe. (b) in-flight
  or post-CAS-publication (indistinguishable from outside) — replay finds
  `dispatched` without `completed` = **in-doubt**: append an escalated
  terminal envelope naming the operation; never auto-redispatch an
  artifact-producing stage. (c) post-completion, pre-evidence — resume
  narration via the idempotent append. (d) post-append — replay observes
  the existing record. No exactly-once claim is made for model
  execution; the system is effectively-once via fail-closed escalation.
  Orphaned CAS artifacts from in-doubt operations are harmless
  (content-addressed) and must be noted in the exit report.
- **E-SALSA-2-11-06 (test-failure-to-fix path).** No stage-contract
  change. On test `FAIL`, a deterministic transformer in orchestration
  derives schema-valid `review-findings.v1` bytes
  (`{"verdict": "HOLD", "findings": [...]}`) from the persisted failed
  `test-report.v1`. Every findings entry carries explicit provenance:
  `{"source": "deterministic-test-transformer", "test_report":
  "<digest>", "patch": "<digest>", ...diagnostics}`. The derived artifact
  is CAS-persisted; the fix stage's `StageRecord` inputs reference both
  the derived findings digest and the originating test-report digest
  (lineage). Never reuse preceding review-GO findings as test
  diagnostics; never relabel `test-report.v1` bytes. The strict findings
  parser (top-level `verdict`/`findings` only) accommodates this;
  provenance lives inside findings entries.

**N7a — Decomposition member selection (amendment 2, 2026-11-23;
resolves the plan's blocking `tickets.v1` pre-flight gate).** The
`tickets.v1` artifact is `text/markdown` whose structure is mandated by
the pinned tickets skill (`contracts/stages/tickets.v0.json` `skill_ref`
content hash): each ticket begins with a level-1 heading
`# <TICKET-ID>: <Title>`. The architect ratifies that skill-mandated
template as the binding member-boundary convention:

- A **member boundary** is a line matching `^# <PARENT>-<SUFFIX>: `
  where `<PARENT>` is the parent ticket identifier carried in the
  planning request and `<SUFFIX>` is `[A-Za-z0-9]+`. The document
  preamble heading (`# <PARENT>: …`, no suffix) is not a member.
- **Member canonical bytes** run from the first byte of its boundary
  line to the byte before the next boundary line, or to EOF for the
  last member (trailing shared sections are deterministically part of
  the last member; acceptable and documented).
- `ticket_index` is the zero-based position in boundary-line order.
  `ticket_digest` = SHA-256 of the member's exact canonical bytes.
- **Fail closed** at admission on: zero members, duplicate member IDs,
  out-of-range index, or a decomposition whose preamble heading does not
  name `<PARENT>`.
- No ticket-level repository-binding field exists; per the plan, the
  sole validated request target repository is the authoritative binding.
  Do not invent such a field or an equality check against it.

This is an architect-ratified convention citation, not a builder-invented
parser; the plan's corresponding Phase-0 gate is thereby **resolved**.
The other blocking gates (execution identity source, post-PASS
result-tree producer, canonical archive representation) remain builder
reconnaissance duties, verifiable in code.

### Normative requirements

**N1 — Durable execution workflow.** A Restate-hosted workflow composes
`code → review → fix → test` over the merged stage runner. Review
verdicts gate advancement: review GO → test; review defects → fix, then
re-review. The fix loop is bounded (policy-configured iteration cap,
same discipline as the planning gates); exhaustion appends an
**escalated** terminal envelope naming the gate, iterations, and defects
— never a silent stop. Every stage boundary is journaled; a replayed
workflow must not re-execute completed stages (N3 claims are the
mechanism for artifact-producing steps).

**N2 — Digest-after-verify with lineage.** Per defect 4's ratified
resolution (above). The workflow computes the final result-tree digest
only after the test stage passes; that digest is what evidence carries
and what 2-13 will expose to the PR. Re-digest-with-lineage is the only
legal mutation path after that point, and `salsa check consistency`
must detect silent mutation.

**N3 — Durable idempotency claims.** Per E-SALSA-2-10-04 (above). The
claim table/op lives with the workflow state; scope covers at minimum
bundle-export artifacts and the final result-tree digest.

**N4 — `test-command.v1` produced at dispatch.** Per E-SALSA-2-10-01
(above). Absent/malformed command remains the runner's fail-closed
error; this ticket makes the well-formed artifact exist for real runs.

**N5 — Digest-asserting approval consumption.** Before the first
execution stage runs, the workflow consumes its approval by presenting
the exact plan digest it is about to execute (SALSA-2-08 mechanism);
consumption failure is terminal and fail-closed. The three-way binding
gate = approval = consumption must hold for every execution run.

**N6 — Execution evidence.** Each stage appends its `StageRecord` with
digest-addressed inputs/outputs (bundle, diff, review verdict, test
transcript); the terminal envelope is `accepted` (basis including
machine verdicts) or `escalated`. The full trail must verify with
`salsa verify-chain` and `salsa check consistency`.

### Out of scope

- GitHub App identity, draft PR creation, PR-comment rendering
  (SALSA-2-13).
- Identity-config enforcement wiring (SALSA-2-06).
- Phase 2 exit dogfood run (SALSA-2-15).
- Auto-merge of any kind (D4: merge authority stays human).
- Changes to locked paths (`contracts/schemas/*`, `contracts/tests/*`,
  policies, ADRs). Stage contract files (`contracts/stages/*`) are not
  locked, but this ticket expects **no** stage-contract change — the
  consumer conforms to the merged contracts; any apparent need to the
  contrary is an escalation.
- New external crates (`crates/Cargo.lock` package set frozen).

## 3. Acceptance criteria

- [ ] AC1: A durable workflow executes code → review → fix → test over
  the merged stage runner; review defects drive bounded fix cycles;
  exhaustion yields an escalated terminal envelope (N1).
- [ ] AC2: The result-tree digest recorded in evidence is computed only
  after the test stage passes; post-digest mutation requires
  re-digest-with-lineage and silent mutation is flagged by
  `salsa check consistency` (N2, defect 4).
- [ ] AC3: Durable atomic idempotency claims exist; a replayed step
  returns the claimed digest; same-key/different-bytes is a typed
  fail-closed mismatch, with tests for both (N3, E-SALSA-2-10-04).
- [ ] AC4: `test-command.v1` is produced at dispatch, CAS-stored,
  digest-referenced in the test stage's inputs; a real workflow run's
  test stage consumes it (N4, E-SALSA-2-10-01).
- [ ] AC5: The workflow consumes its approval digest-assertingly before
  stage one; mismatch or consumption failure is terminal fail-closed
  (N5, requires merged SALSA-2-08).
- [ ] AC6: Per-stage evidence records and a terminal envelope append for
  a complete run; `salsa verify-chain` and `salsa check consistency`
  pass over the result (N6).
- [ ] AC7: DoD green: `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace` from
  `crates/`; `npm test` in `contracts/tests`; no locked file touched; no
  model-name literals outside `config/`.

## 4. Validation

Factory planning run first (this ticket's plan is T2: multi-crate,
workflow-composition semantics). Builder validation: unit + conformance
tests against the stage-runner's existing test fixtures (mock gateway,
scripted stage outputs) for the loop/claims/digest logic; live
end-to-end execution (real sandbox + facade + models) is SALSA-2-15's
exit evidence, not this ticket's DoD — mirror 2-10's pattern of
`#[ignore]`d live conformance tests where live infrastructure is
required.

## 5. Permitted new dependencies

None. Workspace crates and already-locked packages only.
