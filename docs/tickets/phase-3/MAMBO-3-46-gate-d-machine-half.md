# MAMBO-3-46 — Program layer: Gate D machine half — independent DAG re-validation

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** S ·
**Status:** MERGED — landed 2026-12-08 via operator lane after pipeline
round 11 take 2 was killed (kill evidence seq 501); salvaged take state
finished by operator-dispatched agent, reviewed and cherry-picked to main.
Originally first of the Gate D split (parent SALSA-3-36 was
CUT after the code-stage builder escalated it Substantive as an XL
single-commit member, evidence seq 445; the split follows the
builder's own seam analysis).

**Depends on:** SALSA-3-35 (decomposition artifact + DAG manifest —
this gate's input).

**Spec basis:** ADR-0012 §Decision item 5 (machine half only); gap
ledger row #53; SALSA-3-36 §0 intake clarifications (operator/
mario-guerra, 2026-12-08), which carry over verbatim; the existing
happy-gate machinery.

## 0. Intake clarifications (operator/mario-guerra, 2026-12-07; gate product-clarification, evidence seq 447)

1. **Durable state owner and transitions.** The evidence chain is the
   only durable state owner; queue state is derived from it, never
   stored (`crates/runs` queue-derivation rules). The
   `ProgramDecompositionWorkflow` appends every record; this ticket
   adds no new state store and no new transition record.
   - *Pass:* the machine half runs inside decomposition completion,
     before the terminal envelope is appended. The terminal envelope
     carries outcome `Pending` and pins the validated
     decomposition-tree.v1 index digest in the terminal tickets-stage
     record's `artifacts` digest list (see item 4). Under the
     derived-queue rules, a program run whose latest envelope is
     `Pending` with no consumptions sits at `awaiting-ratification`
     (sub-status converged) — the parked state Gate D's human half
     (MAMBO-3-47) later consumes.
   - *First machine-half failure:* re-enter the tickets stage exactly
     once with the violation set as revise context; the rerun's
     attempts and defects are evidence-recorded in that stage record
     (mirrors Gate P's bounded-rework convention, SALSA-3-36 §0.4).
   - *Second machine-half failure:* terminal envelope with an
     `Escalated` outcome naming the gate (`gate-d-machine`) and the
     violation set as defects; derived queue = escalated, human
     disposition required.
2. **Canonical digest.** Gate D binds the **decomposition-tree.v1
   index digest** — the CAS ref of the `DecompositionTreeIndex`
   (schema version plus a path→CAS-ref map covering every emitted
   file, including `program-dag.json`). The stage produces it, stores
   it in CAS, and records it in the tickets stage record's
   `artifacts` digest list of the terminal envelope; readers obtain
   it from that envelope (item 4 fixes the exact recording
   mechanics). Binding the index transitively pins the
   `program-dag.json` manifest (reachable only through an index
   entry), so the tamper check is two-level: member bytes re-hashed
   against their index refs, and the index digest checked against
   the envelope-recorded digest. Binding the bare manifest digest
   alone would leave ticket members unpinned and is explicitly not
   the design.
3. **Acceptance authority.** The factory's own pipeline is the
   acceptance authority for this ticket: the standard T2 gates
   (human plan approval by a principal with `approve` in
   `config/identity.v1.toml`, then code/review/fix/test) plus the
   green DoD and the workflow tests in §3. No additional named
   operator must separately accept the machine-half behavior or the
   `awaiting-ratification` parked state — that state is already live
   factory behavior (program MAMBO-E-01) and is validated here by
   workflow tests. Per-run human acceptance of a parked DAG tree is
   deliberately NOT this ticket: that is Gate D's human half,
   `mambo approve dag` (MAMBO-3-47), exercised by an authorized
   operator per the identity model carried over from SALSA-3-36 §0.1.
4. **Envelope recording mechanics (clarification round 4, Q1).** The
   frozen `EvidenceEnvelope` contract is NOT modified — no terminal
   artifact map is added. Where this ticket says "artifact map" it
   refers to the decomposition workflow's internal
   `BTreeMap<String, ArtifactRef>` keyed `decomposition-tree.v1`
   (`crates/orchestration/src/decomposition.rs`, the stage result's
   `artifacts`), which is workflow plumbing, not envelope schema.
   Acceptance means: the decomposition-tree.v1 index digest is
   present in the terminal **tickets-stage record's `artifacts`
   digest list** (the stage already records the tree ref first in
   its recorded artifacts). Gate D binds by digest equality against
   that list — the same scan-the-stage-artifact-lists convention
   execution admission already uses for `decomposition_digest`
   (`crates/orchestration/src/execution/admission.rs`). Any change
   to the evidence-envelope schema is explicitly NOT authorized.
5. **Durable violation-set handoff on first failure (clarification
   round 4, Q2).** The handoff uses existing persisted mechanisms
   plus one new logical artifact key — no new state store:
   - The machine-half validator is deterministic over the pinned
     artifact tree. On first failure its violation set is serialized
     to CAS via the existing `ArtifactStore` under the new logical
     key `gate-d-violations.v1` (a JSON array of violation strings),
     and that artifact ref is recorded in the failed attempt's stage
     record artifacts.
   - The one permitted re-entry of the production
     `execute_tickets_stage` path receives the violation set through
     the stage's EXISTING `violations_context` parameter (the same
     channel the stage self-lint loop already uses), resolved from
     that CAS artifact. No new field is added to the decomposition
     request or stage request.
   - Recovery: the `ProgramDecompositionWorkflow` is a durable
     (journaled) workflow, so the sequence validate → persist
     violations → re-enter is exactly-once under replay. A resume
     between validation failure and re-entry replays the journal:
     the CAS put is idempotent (content-addressed), and the
     deterministic validator re-derives the identical violation set,
     so the run can neither double re-enter nor lose the violations.

6. **Single-commit delivery discipline across fix loops (binding,
   learned from review of execution 777866f7, findings
   sha256:937d48bd… and sha256:9e67d3ab…).** The repository invariant
   requires exactly ONE builder commit containing the implementation,
   tests, and report. Fix-stage iterations MUST NOT append commits:
   - Every fix loop amends the single builder commit in place
     (`git commit --amend`) — never `git commit` a new one. Before
     handing back to review, the builder verifies
     `git rev-list --count <pinned-base>..HEAD` prints exactly `1`.
   - The candidate branch must contain only the builder's own commit
     from the pinned base; no unrelated commits may enter the range.
   - The verified-facts report's diff section MUST name the pinned
     base commit as the comparison base and list exactly the paths in
     `git diff --name-only <pinned-base>..HEAD` — no more, no fewer.
   - The candidate touches only paths required by this ticket; files
     outside the orchestration/contracts/runs crates and the report
     path (e.g. `products/`) must not appear in the diff.

7. **Authorized test harness, builder routing, and report location
   (clarification round 6).**
   - **Test harness (Q1).** The machine-half validator MUST be a
     deterministic pure function over the pinned artifact-tree bytes
     (no store handle in its signature), so the fixture-class checks
     (AC1 corpus classes, tamper refusal, table-driven violations)
     run as plain `cargo test --workspace` tests with no credentials
     and no `#[ignore]`. The cases that genuinely require the
     persisted `ArtifactStore` and the production
     `execute_tickets_stage` re-entry use the repository's
     ESTABLISHED disposable-database convention — the
     `DisposableStore` harness pattern in
     `orchestration/tests/decomposition_workflow.rs`
     (`MAMBO_TEST_ADMIN_DATABASE_URL` / `MAMBO_TEST_MIGRATE_DATABASE_URL`
     / `MAMBO_TEST_WRITER_DATABASE_URL`,
     `#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]`).
     That convention is the ONLY authorized exception to AC6's
     no-`#[ignore]` rule. The builder sandbox does NOT provision the
     test-database credentials, so the builder is NOT required to
     execute the credentialed tier; it MUST author those tests to the
     convention exactly, and the verified-facts report MUST list the
     precise command (env vars + `cargo test -- --ignored` filter) for
     the operator. The operator's execution of that tier is a
     ratification-time operational check (§0.9), NOT an acceptance
     condition of the builder commit. No new store implementation,
     in-memory stub of `ArtifactStore`, or new dependency is
     authorized.
   - **Builder routing and cost (Q2).** No model pin: the builder
     model is whatever the factory routing table of record assigns to
     T2 execution stages. The implementation cost envelope is the
     execution request budget fixed at dispatch together with the
     frozen per-stage contracts in `contracts/stages/`; this ticket
     changes neither and authorizes no overrides.
   - **Verified-facts report (Q3).** Path:
     `docs/reports/phase-3/MAMBO-3-46-verified-facts.md`, delivered
     inside the single builder commit. Minimum contents: (a) the
     pinned base commit and the exact
     `git diff --name-only <pinned-base>..HEAD` path list (§0.6);
     (b) full DoD command transcripts (fmt, clippy, test); (c) an
     AC-by-AC mapping to the implementing code and tests; (d) the
     exact operator command for the credentialed disposable-database
     tier (§0.7 Q1).

8. **Credentialed-tier fidelity and loader-finding distinctness
   (binding, learned from review of execution 9dbadfbf…, findings
   sha256:f8bcd65e…).** Three requirements earlier rounds failed:
   - **Runnable pinned Git fixture.** Any checkout fixture a
     credentialed test constructs MUST be a real Git repository
     (`git init` + commit inside the test's temp dir is sufficient)
     whose pinned target ref is the actual 40-hex commit id of that
     fixture repository. The exact ignored-test command documented in
     the verified-facts report must pass against the committed code
     with no local source patches; a suite that abandons before
     reaching Gate D does not count as coverage.
   - **Production-path persistence, mutation-resistant.** The
     first-Gate-D-failure case MUST trigger a deterministic Gate D
     defect while the real `execute_tickets_stage` runs its Gate D
     phase (for example by pinning an index digest whose member set
     deterministically fails validation) and MUST assert both the
     persisted `gate-d-violations.v1` artifact and the retry handoff
     from the values `execute_tickets_stage` itself returns or
     persists. Reconstructing persistence in test code is prohibited:
     the test must fail if the production persistence call is
     deleted.
   - **Distinct loader findings.** The member loader must emit
     path-specific findings that distinguish an ABSENT member object
     from a CORRUPT or UNREADABLE one, retaining the store's
     classification and corruption reason verbatim in the finding
     text, and these loader findings merge canonically (sorted,
     deduplicated) with the pure validator's findings into the single
     violation set.

9. **Delivery boundary and pinned routing authority (clarification
   round 8).**
   - **Delivery boundary (Q1).** YES — AC6 is amended as asked:
     acceptance of the builder commit is satisfied by (a) the
     committed credentialed-tier tests authored exactly to the §0.7
     convention and the §0.8 fidelity requirements, and (b) the
     committed verified-facts report containing the exact
     credentialed-tier command (env vars + filter). The operator's
     execution of that command is a post-acceptance operational check
     performed at ratification, outside this commit's acceptance
     criteria; a failure there is handled by the operator as a new
     defect, not by this ticket. Reviewers evaluate the credentialed
     tests statically (fixture validity, §0.8 mutation-resistance,
     convention conformance) — they do not require credentials.
   - **Routing and budget authority (Q2).** The authoritative routing
     table is `config/routing.v2.toml`, version string `routing.v2`,
     at this ticket's pinned base commit. Under it: code and fix
     stages route to the Anthropic model that table names for them,
     via the `anthropic-messages` relay; review routes to the OpenAI
     model it names (different-model independence). The table's
     entries are authoritative and are deliberately not restated here
     (the workspace conformance guard forbids routing model
     identifiers outside `config/`). The authoritative budgets are
     `request_budget_defaults.execution_usd = 30.0` (USD) for the
     execution request, the frozen per-stage envelopes in
     `contracts/stages/*.v0.json` (code: 3600 s wall clock, $20,
     10000 turns; fix and review per their own contracts), and the
     `[daily_ceiling]` in the same routing table. This ticket changes
     none of these and authorizes no overrides.

10. **Terminal-envelope topology: escalation requires the completed
    retry (round-9 review finding, operator-ratified 2026-12-08).**
    The round-9 candidate repeatedly failed one review finding; its
    final, narrowed form is binding here so no builder rediscovers
    it. `validate_terminal_decomposition_envelope` MUST NOT accept a
    terminal Gate-D-failed Tickets record merely because the envelope
    outcome is `Escalated`: a terminal Gate D escalation is valid
    ONLY when the envelope contains two adjacent Gate-D-failed
    Tickets attempts — the first failure, then the retry's failure,
    with the terminal failure following the first. The sequence
    `Critique(GO) → one Gate-D-failed Tickets record → Escalated`
    (no retry) is a MALFORMED envelope and must be rejected by
    validation. The test suite MUST include the converse malformed
    cases for BOTH outcomes: an unretried Gate-D failure with outcome
    `Pending` AND an unretried Gate-D failure with outcome
    `Escalated` (the round-9 candidate tested only the former — the
    mutation-vulnerable-test class §0.8 forbids).

11. **Verified orchestration seams (operator-verified against the
    pinned base, 2026-12-08).** Round-10 planning stalled because the
    architect could not verify the production seams from the supplied
    context and proposed a conditional "escalate if the seam is
    absent" branch. The seams exist; they are verified and binding
    here so the plan relies on them unconditionally and invents no
    new durable state:
    - **Production registration.** `ProgramDecompositionWorkflow`
      (struct at `crates/orchestration/src/lib.rs:627`, handler
      `run`) is bound into the served endpoint at
      `crates/orchestration/src/lib.rs:1177` via `long_running(...)`,
      alongside `ProgramStageService`. Gate P dispatches it keyed
      `{request_id}--decomposition-1` (send-URL construction at
      `crates/mambo-cli/src/lib.rs:1783`).
    - **Journal boundary.** Inside `run`, every stage executes
      through `ctx.service_client::<ProgramStageServiceClient>()`
      `.execute_decomposition(Json(stage_request)).call().await`.
      This is a Restate workflow-context service call: the completed
      request/response pair is journaled, and on replay the recorded
      `DecompositionStageExecutionResponse` values are returned in
      order without re-execution (ADR-0001 durable execution — the
      identical pattern `PlanWorkflow` and `ProgramWorkflow` already
      rely on in the same file). The workflow rebuilds the in-memory
      `DecompositionMachine` on replay by re-applying those recorded
      responses through `machine.apply_response(...)` in the same
      driver loop before any new stage executes.
    - **Consequence for the retry architecture.** The Gate-D failed
      attempt count, retry phase, artifact bindings, and the next
      stage request derived by `machine.stage_request()` are pure
      functions of the ordered response history the machine has
      applied (equivalently, of the stage records it accumulates
      into its envelope). They MUST live as `DecompositionMachine`
      state reconstructed via the replay above. No new journal
      operation, no new request/result contract, no external durable
      store, and no machine serialization is needed or permitted.
    - **Artifact loading.** `ArtifactStore::get(&self, digest:
      &str) -> Result<Option<Artifact>, ArtifactStoreError>`
      (`crates/artifact-store/src/lib.rs:142`) is the production
      content-addressed read; Gate D's machine half reads member
      artifacts through the store handle already threaded into
      `ProgramStageService`.
    - **`DisposableStore` is test-only.** It is the existing
      integration-test fixture at
      `crates/orchestration/tests/decomposition_workflow.rs:36`
      (disposable Postgres-backed store for workflow tests); it is
      not a production mechanic and requires no production
      verification.
    - **No escalation branch.** Because the seams above are verified,
      a plan whose builder member conditionally "stops and
      architecturally escalates if the seam is absent" is MALFORMED:
      the single builder member must be commit-deliverable against
      these seams unconditionally.

    Cited seams (machine-checkable form of the verified seams above,
    MAMBO-3-57; `mambo ticket lint` resolves each entry at the pinned
    base commit via `git show`, never the working tree):

    Cited seams:

    - `crates/orchestration/src/lib.rs:ProgramDecompositionWorkflow`
    - `crates/orchestration/src/lib.rs:run`
    - `crates/orchestration/src/lib.rs:ProgramStageService`
    - `crates/mambo-cli/src/lib.rs`
    - `crates/artifact-store/src/lib.rs:ArtifactStore`
    - `crates/artifact-store/src/lib.rs:get`
    - `crates/orchestration/tests/decomposition_workflow.rs:DisposableStore`

---

## 1. Why — the gate's machine half must be independent of the stage

The decomposition stage self-lints its own output; trusting that
self-report would make the stage its own evaluator. Gate D's machine
half re-validates the converged artifact tree independently, so the
human who later ratifies (MAMBO-3-47) reviews work a second
implementation has already proven structurally sound. This ticket
builds ONLY the machine half; ratification, authority, and
publication are MAMBO-3-47 and MAMBO-3-48.

## 2. Required change

1. **Independent re-validation.** On decomposition completion the
   program workflow re-validates the artifact tree independently of
   the stage's self-lint (defense in depth, evaluator independence):
   every ticket through the real linter
   (`contracts::ticket_lint`), plus DAG structural checks — acyclic,
   every edge resolves to a member, risk tiers within the policy
   vocabulary, budget allocations sum within the program envelope,
   every P0 PRD requirement covered by at least one ticket.
2. **Fail-closed rework.** Any machine-half failure fails closed back
   to the decomposition stage with the violation set as revise
   context, exactly once; a second machine-half failure escalates
   (mirrors Gate P's bounded-rework convention per SALSA-3-36 §0.4).
3. **Terminal parked state.** A tree that passes the machine half
   leaves the program parked at `awaiting-ratification` (the state
   the live MAMBO-E-01 program already demonstrates), recording the
   validated decomposition-tree.v1 index digest the human half will
   bind to (§0.2).
4. **Tamper evidence.** The machine half operates on the pinned
   artifact tree by digest; any post-stage mutation of a member is a
   digest mismatch and refuses fail-closed.

## 3. Acceptance criteria

1. [ ] The SALSA-3-35 decomposition fixture corpus passes the machine
   half and parks at `awaiting-ratification` with the validated
   decomposition-tree.v1 index digest recorded (workflow test).
2. [ ] The machine half refuses a tampered artifact tree (one ticket
   mutated post-stage) — digest mismatch, fail closed (test).
3. [ ] The checks catch each fixture class: lint-violating ticket,
   cyclic DAG, dangling edge, over-envelope allocation, uncovered P0
   (table-driven tests, independent of the 3-35 stage self-lint
   implementation).
4. [ ] First machine-half failure re-enters decomposition exactly once
   with the violation set as revise context; a second failure
   escalates (workflow test).
5. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.
6. [ ] Test-liveness requirements (binding, learned from review of the
   prior execution 51d5a3b6, findings sha256:4a746459… and
   sha256:02176f0c…):
   - Every validator/fixture-class test runs under a plain
     `cargo test --workspace` from `crates/` — not `#[ignore]`d, not
     gated behind feature flags, external services, or environment
     variables. The ONLY authorized exception is the credentialed
     disposable-database tier defined in §0.7 (Q1), which follows the
     repository's established `DisposableStore` convention. Delivery
     is satisfied by the COMMITTED credentialed-tier tests plus the
     verified-facts report's exact operator command (§0.9); the
     operator's execution of that command is an operational check
     outside this commit's acceptance.
   - The credentialed-tier cases (§0.7) exercise the persisted
     `ArtifactStore` and the production `execute_tickets_stage` path
     (not reimplementations or stubs of either).
   - The index-binding case feeds the Gate-D-produced terminal
     envelope through the established queue derivation
     (`crates/runs`) and asserts the run derives
     `awaiting-ratification` — in the same test, not only via the
     pre-existing classifier fixture. It lives in the credentialed
     workflow tier (§0.7) because producing the terminal envelope
     requires the persisted store.
7. [ ] Single-commit delivery (binding, §0.6): the final candidate is
   exactly one commit from the pinned base
   (`git rev-list --count <pinned-base>..HEAD` = 1), its diff touches
   only ticket-scoped paths, and the verified-facts report names the
   pinned base and the exact delivered path list.

## 4. Out of scope

- `mambo approve dag`, `mambo program show`, the program-authority
  record (MAMBO-3-47).
- Ticket publication (MAMBO-3-48).
- Dispatch of ratified tickets (SALSA-3-37); rollup (SALSA-3-38).

## 5. Permitted new dependencies

None. Linter, evidence, and digest machinery all exist.
