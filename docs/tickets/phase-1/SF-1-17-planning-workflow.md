# SF-1-17: The planning workflow — durable orchestration of the loop

**Sprint:** 4 · **Priority:** P0 · **Effort:** L · **Status:** DEFERRED UNTIL SF-1-02, SF-1-12, SF-1-13, SF-1-14, SF-1-15, SF-1-16

## 1. Overview

The first durable workflow: intake-classify → context-snapshot → architect →
critique → (revise ⇄ critique, bounded) → happy-gate → tickets, as Restate
handlers that drive the stage runner and assemble the final evidence
envelope. Read-only, zero blast radius: the workflow's only outputs are
artifacts and evidence.

## 2. Technical

Spec: ADR-0001 (port boundary: Restate idioms stay in `orchestration`;
stage logic receives plain inputs and returns evidence fragments — the
adapter convention is normative), README build phases (the loop), SF-1-02
spike report (adopt its patterns; if the spike concluded no-go, this ticket
is blocked on the operator's fallback decision — check before starting),
stage contracts from SF-1-16.

- One workflow handler per request (`plan` workflow keyed by request id,
  idempotent). Each stage execution is a journaled step calling the
  stage-runner service with (stage contract ref, input artifact ids);
  the runner returns the stage's evidence fragment + output artifact ids.
- **Loop semantics:** critique or happy-gate `HOLD` routes to `revise`
  per the contract's `route_on_hold`; the loop counter is workflow state,
  bounded by `max_loops` from the contract; exhaustion ⇒ workflow
  completes with outcome `escalated` (operator decides — the workflow
  never silently retries past the bound).
- **Happy-gate** is a stage like any other (go-hold): GO proceeds to
  `tickets`; its model-set disjointness is recorded in evidence (the
  independence *test* is a later verification-bill item — do not
  implement enforcement here, record the data).
- **Envelope assembly:** the workflow accumulates stage records in
  journal state; at terminal state (accepted path ends after `tickets`;
  `escalated`/`abandoned` otherwise) it assembles the complete evidence
  envelope via `contracts` types — provenance (workflow_version
  `plan.v1`, policy_version `risk-tiers.v0`), stages, policy decisions
  (SF-1-13), economics (utilization from SF-1-11), outcome — validates
  it, and appends it to the evidence store (SF-1-05) as the request's
  single terminal envelope. `outcome.status: accepted` requires
  `acceptance_basis` per schema — for a planning request the basis is
  `["human-verdict"]` (the operator's plan approval, recorded as a
  decision on the `plan-approval` surface). Until the operator approves
  (manual in P1), terminal status is `pending`.
- **The planning package artifact** (`tickets` stage output): versioned
  bundle (plan document + ticket files + architecture notes) stored
  content-addressed, referenced from evidence `artifacts`.
- Workflow-level span (SF-1-08) parents all stage spans.

## 3. Validation

- Integration test with the fake gateway (SF-1-14 testing feature):
  scripted verdicts drive — happy path (GO first pass); revise loop
  (HOLD, HOLD, GO — assert 2 loop iterations recorded, attempts
  correct); loop exhaustion ⇒ `escalated`; kill the process mid-loop and
  resume (Restate journal) ⇒ no duplicated stage executions, envelope
  identical to uninterrupted run (minus timing); terminal envelope
  validates against the schema and lands in the store exactly once.

## 4. Acceptance criteria

- [ ] Full loop executes end-to-end against fixtures; all four scripted
      scenarios green.
- [ ] Crash/resume test proves durability with no re-executed side
      effects and exactly one terminal envelope.
- [ ] No Restate type appears in any crate except `orchestration`
      (compile-time check: other crates don't depend on `restate-sdk`).
- [ ] Envelope validates via `contracts` before append; append is the
      only evidence write the workflow makes.

## 5. Dependencies

- Blocked by: SF-1-02 (patterns/go-no-go), SF-1-12, SF-1-13, SF-1-14,
  SF-1-15, SF-1-16. Blocks: SF-1-18, SF-1-19.

## 6. Cross-boundary impact

Workflow version string `plan.v1` appears in evidence provenance — freeze
on merge. The stage-runner service interface is shared with SF-1-14 —
coordinate its final shape in that ticket's types, consumed here.

## 7. Permitted new dependencies

`restate-sdk` (version pinned by the SF-1-02 report) in `orchestration`
only.

## 8. Out of scope

Execution loop (Phase 2); auto-approval of plans (operator approves
manually in P1); retries beyond the taxonomy the runner already applies;
any GitHub interaction; parallel stage execution (the loop is sequential
by design in P1).
