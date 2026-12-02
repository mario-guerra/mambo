# SALSA-3-37 — Program layer: dependency-aware durable dispatch

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** L ·
**Status:** PROPOSED — fourth of the ADR-0012 chain.

**Depends on:** SALSA-3-36 (ratified, published ticket DAG +
program-authority record — this workflow's input).

**Spec basis:** ADR-0012 §Decision items 6–7; gap ledger row #53;
SALSA-3-24 (plan execution closure — the member-level semantics this
workflow composes); phase-3 README "Direct-ingress dispatch boundary"
and its accepted concurrency limitation; ADR-0011 (merge autonomy,
unchanged).

## 1. Why — the work queue must be the machine's job

After Gate D the operator today would still hand-run `salsa plan`,
`salsa approve plan`, and `salsa execute` per ticket, in dependency
order, tracking readiness mentally — exactly the harness-not-factory
posture gap #53 names. The queue, the ready-set, and the sequencing
are mechanical consequences of the ratified DAG plus the evidence
chain; the machine must own them.

## 2. Required change

1. **Program dispatch workflow.** A durable workflow (Restate, keyed
   by program id) that walks the ratified DAG to completion. The
   **ready set** is derived from evidence at every step — a member is
   ready iff every dependency edge points to a ticket whose state is
   MERGED per the evidence chain (publication/merge records), never
   per internal workflow state. Crash/restart resumes from derived
   state (closure-derivation discipline, SALSA-3-24 precedent).
2. **Per-member pipeline reuse.** Each ready member is driven through
   the EXISTING ticket pipeline: `plan` submission → plan convergence
   and happy gate → plan approval (resolved from the SALSA-3-36
   `program-authority` record for T0/T1; parked awaiting fresh human
   approval for T2+) → execution dispatch → stage gates → merge-policy
   engine. No new per-ticket machinery; the program workflow is a
   driver, not a second pipeline.
3. **Serial dispatch.** At most one member execution in flight at
   launch (single-operator posture, matching the accepted concurrency
   limitation). Concurrency is a recorded non-goal, not a config knob.
4. **Escalation containment.** A member's escalation parks that member
   and transitively its dependents; independent subtrees continue.
   Member retry after an operator disposition follows the operated
   protocol: a FRESH plan lineage for that ticket (re-plan → approve →
   execute), dispatched by the program workflow; the parked lineage is
   left terminal. Retry count per member is bounded; exhaustion parks
   the program with an escalation.
5. **Budget enforcement.** Cumulative member spend is attributed to
   the program id and checked against the epic envelope before every
   dispatch; a would-exceed dispatch parks the program with an
   escalation (never silent truncation).
6. **Operator controls.** `salsa program pause <id>` /
   `salsa program resume <id>` (evidence-narrated); `salsa program
   show <id>` gains live queue state: ready set, in-flight member,
   parked members with reasons.

## 3. Acceptance criteria

1. [ ] Live: a ratified sample program with ≥3 tickets and ≥1 dependency
   edge runs unattended through ≥2 member merges in dependency order,
   with per-member plan/evidence chains referencing the program chain
   (verified via `salsa evidence` on both levels).
2. [ ] Ready-set derivation is evidence-only: a workflow test kills and
   restarts the dispatch workflow mid-program and asserts identical
   derived state; a member whose dependency lacks a merge record is
   never dispatched.
3. [ ] T0 member dispatches without operator action (authority record);
   T2 member parks awaiting fresh human plan approval (tests).
4. [ ] Escalation containment: with members B,C depending on A and D
   independent, an escalation on A parks B,C while D proceeds;
   post-disposition retry of A creates a fresh plan lineage and the
   program completes (workflow test against stubbed pipeline).
5. [ ] Envelope breach parks the program with an escalation before the
   offending dispatch (test).
6. [ ] Serial invariant: at no point do two member executions overlap
   (asserted over the test run's evidence timestamps).
7. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Parallel member execution, cross-program scheduling, priority
  preemption (gap-ledger material, post-launch).
- Program rollup view and disposition feedback into unstarted tickets
  (SALSA-3-38).
- Any change to plan/execution closure semantics, merge policy, or
  escalation contracts — the driver composes them as-is.

## 5. Permitted new dependencies

None. Restate workflows, evidence derivation, approvals, the ledger,
and the per-ticket pipeline are existing machinery.
