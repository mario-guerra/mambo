# SALSA-3-24 — Plan execution closure: the factory consumes its own plans

**Sprint:** 3 / W2 · **Priority:** P0 · **Effort:** L · **Status:**
MERGED (architectural discovery f942b49; implementation discovery a3db7ba; implementation 7fff03c; live closure AC5/AC6 complete 2026-12-02 — see docs/reports/phase-3/SALSA-3-24-exit-note.md)

**Depends on:** SALSA-2-11 (execution loop), SALSA-2-12 (`salsa plan`),
SALSA-3-08 (local publication target), SALSA-3-17/3-18 (runs index and
timeline, which must surface the new states). Touches `crates/**`,
`contracts/stages/*.json` only if a stage contract must be added for
dispatch (discovery decides; schemas remain frozen), and
`docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md` Amendment A4 item 2; enterprise gap ledger
row #35; the D4 carve-out this ticket exists to retire.

## 1. Why

Every converged plan in the factory's history sits in
`awaiting-ratification` forever, because plan consumption — dispatching
builders against a converged plan — happens outside the factory:
architect-operated worktrees and background agents, leaving no
grant/consumption evidence (gap #35). The SALSA-2-15 dogfood proved the
execution loop works end-to-end for a single-member plan; the planner,
meanwhile, produces multi-member, discovery-gated plans. The missing
plumbing is the seam between them. Until it exists, the architect is
the factory's execution engine, and the factory is a harness.

## 2. Required change

1. A **dispatch verb** (`salsa execute <planning-request-id>` or
   equivalent — discovery names it): given a converged plan, it
   consumes a digest-bound operator approval of that exact plan
   (`salsa approve plan` precedent; one approval per dispatch,
   consumption chain-recorded) and submits the plan's first
   eligible member as an `implement` execution request through intake
   — the existing F1 front door, no new workflow types.
2. **Multi-member sequencing**: plan members execute in plan order,
   one execution run per member, each run bound on-chain to
   (plan digest, member id). Member N+1 dispatches only after member
   N's run is accepted. Sequencing state is derived from evidence,
   not from new mutable state, so a crashed or restarted control
   plane resumes correctly.
3. **Gate support**: when the plan marks a member as gated (the
   discovery-first pattern from Amendment A3 — a member whose output
   requires architect/operator acceptance before later members run),
   the pipeline parks after that member's run is accepted, visible in
   the runs index as a distinct sub-status, until a digest-bound
   approval referencing the gated member's report artifact is
   recorded; then dispatch resumes. GO acceptance moves from chat
   messages to the evidence chain.
4. **Publication per accepted member** via the existing publish verbs
   (`local` default target); merge authority remains with the
   operator until the merge-policy engine (A4 item 3) lands. Failed
   or exhausted members escalate through the existing escalation
   queue; they do not silently halt the plan.
5. The **runs index and timeline** surface the closure: a planning
   run whose plan is being executed leaves `awaiting-ratification`;
   execution runs are visibly bound to their plan and member; gated
   members show the parked state. Discovery decides whether this
   falls out of existing evidence derivation or needs read-model
   work.
6. **D4 retirement criterion**: after this ticket merges, factory
   tickets whose members fit the sandbox loop's capabilities are
   dispatched through it; the architect-subagent carve-out survives
   only for work the loop cannot yet execute, and each such use must
   name why in the dispatch record.

## 3. Acceptance criteria

1. [ ] A converged multi-member plan is dispatched by the verb and
   runs member-by-member to terminal with zero out-of-band acts:
   approval consumptions, member bindings, gate park/resume, and
   publications all visible in `salsa evidence`/`salsa runs show`,
   and `salsa verify-chain` clean over the whole journey.
2. [ ] Gate behavior proven live: a discovery-gated plan parks after
   the gated member, the runs index shows the parked sub-status, a
   digest-bound GO approval resumes it, and a withheld GO leaves it
   parked indefinitely (no timeout dispatch).
3. [ ] Sequencing recovery proven by test: killing/restarting the
   control plane mid-plan neither re-dispatches an accepted member
   nor skips an unaccepted one (evidence-derived resume).
4. [ ] A failed member (review NO-GO exhausted or test fail
   exhausted) escalates through the existing escalation queue; the
   plan does not advance past it; operator disposition is recorded.
5. [ ] **At least one real factory ticket member** (not a synthetic
   fixture) executes end-to-end through the loop under this
   machinery, producing a published result tree the operator merges;
   the exit note records its spend versus the equivalent D4 dispatch.
6. [ ] The runs index shows zero plans stuck in
   `awaiting-ratification` for plans dispatched under this ticket;
   gap #35's "~40 historical converged plans" figure stops growing.
7. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test
   --workspace`; ajv suite green from `contracts/tests`.
8. [ ] Exit note in `docs/reports/phase-3/` including the D4
   retirement statement (§2 item 6) and an honest capability boundary:
   which ticket shapes the loop can and cannot yet execute.

## 4. Out of scope

- Autonomous merge (A4 item 3 — the merge-policy engine; until then
  the operator merges published results).
- GitHub-issue intake (A4 item 4).
- New workflow types (`review`, `fix`, `investigate`, `maintenance`
  remain reserved; this ticket widens `implement` consumption only).
- Parallel member execution (members are strictly sequential in this
  ticket; concurrency is future work).
- Changes to frozen schemas (`contracts/schemas/*`); if closure
  appears to require one, that is an escalation, not a change.
- Improving the sandbox loop's coding capability (stage skills,
  budgets, images) beyond what dispatch itself requires — capability
  gaps found during AC5 are recorded, not fixed here.

## 5. Permitted new dependencies

None. Workspace-existing crates only; the dispatch verb composes
existing seams (intake client, approvals, evidence, runs read-model,
Restate orchestration).

## 6. Amendment

(amended 2026-11-30, architect approval of the discovery report,
`docs/reports/phase-3/SALSA-3-24-discovery.md`, merged f942b49)

- **Discovery GO accepted.** The report's §6 determinations, §7
  locked-path matrix, and §8 touch-set are binding for the Phase 1
  implementation decomposition.
- **Dispatch seam ratified (ticket §2.1 corrected by discovery).**
  §2.1's "through intake — the existing F1 front door" was falsified:
  intake routes every request to `PlanWorkflow` and no
  intake→ExecutionWorkflow path exists. Dispatch invokes
  `ExecutionWorkflow` via direct Restate ingress — the SALSA-2-15
  precedent — exactly as the discovery §8 touch #1 specifies. Routing
  `implement` envelopes through intake's HTTP seam remains future
  work and is not required by any AC of this ticket.
- **Open question 1 (gate-declaration syntax):** decided by the
  Phase 1 decomposition; constraints fixed here — a single dedicated
  line inside the member section of the digest-bound decomposition,
  parsed fail-closed (malformed declaration = error, absent
  declaration = ungated), per discovery §6.1.
- **Open question 2 (gate-GO approval surface):** a `salsa approve`
  subcommand extension, not logic inside the execute verb — approvals
  remain a distinct, digest-bound CLI surface (W3 ruling precedent).
- **Open question 3 (member-binding presentation):** raw consumer
  keys in `runs show` are acceptable for this ticket; friendlier
  labels are optional scope, not an AC.
- **Residual concurrency race acknowledged** (discovery §6.8): two
  concurrent operator invocations of the dispatch verb may
  double-dispatch the same member under two fresh approvals; bounded,
  lineage-visible, accepted under the single-operator CLI posture.
  The Phase 1 plan must state it; detection derives from the same
  sequencer derivation.
