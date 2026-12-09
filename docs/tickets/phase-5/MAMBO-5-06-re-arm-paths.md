# MAMBO-5-06 — Re-arm paths for work that died for reasons other than plan quality

**Sprint:** 5 · **Priority:** P1 · **Effort:** L · **Status:**
MERGED (`177b06e`) (dispatch gated: per the phase-5 README, nothing in this
phase dispatches while program 10 has a run in flight)

**Depends on:** nothing in-phase. Sibling precedents it must follow,
not fork: the gap-#62 environment re-arm (deterministic retry
identity, lineage guard, `execution.retry_of`), the gap-#73
review-grant lane (grant recorded as a measure on the disposition,
one-per-request discipline), and SALSA-3-39 (durable-facts-only
reconstruction, deny_unknown_fields request types).

**Spec basis:** gap-ledger #77 and #79 — one family: re-arming work
that died for reasons other than plan quality. #77: MAMBO-10-02
execution 01a23d79 (2026-12-03) exhausted its review-hold budget plus
the gap-#73 grant on genuine quality defects and the only path forward
was a full ticket resubmission (planning request 01a23def), repeating
a planning phase whose output was already converged and approved.
#79: execution 0cff4ed9 (2026-12-03), evidence seq 297: accept carried
`--grant-review-loops 2`; seq 299: the resumed fix stage escalated
`stage-failure (BudgetDailyCeiling)` at gate=fix with the day's ledger
at $73.49 of $75.00, before any model call; the one-per-request grant
was spent with zero granted loops executed. Frozen contracts and
schemas conform-to, never change: if any part of this design requires
editing `contracts/schemas/*` or `docs/policies/*`, STOP and escalate
per the standing invariants.

## 1. Why

The distinction that matters for re-arm is not what kind of failure
occurred but what the failure impeaches: tooling failures impeach the
environment, quality failures impeach the code take, and neither
impeaches the converged plan.

Today the CLI conflates these. `execute --retry`
(`crates/salsa-cli/src/execute.rs:214`) correctly requires an
accountable REJECT disposition (`rearm_target`,
`crates/salsa-cli/src/execute.rs:293`), but then
`environment_defect_class`
(`crates/salsa-cli/src/execute.rs:367-390`) refuses every defect that
is not a `stage-failure (Tooling)`, telling the operator to "resubmit
the ticket instead" — so a quality-rejected execution forces a replan
of a plan that was already converged, approved, and unchanged. The
closure layer itself does not impose this: `rearm_target` accepts any
rejected escalation; only the defect-class gate restricts the lane to
Tooling.

And a review-loop grant is consumed by arming, not by use:
`review_loop_grant_consumed` (`crates/salsa-cli/src/main.rs:2239-2248`)
returns true as soon as ANY v2 record carries the
`granted-review-loops: ` measure
(`crates/orchestration/src/execution/resume.rs:86-99`) — which the
accept disposition itself does — so when 0cff4ed9's granted fix stage
was refused at facade registration by the daily ceiling (a
pre-invocation refusal the engine already distinguishes:
`FailureTaxonomy::BudgetDailyCeiling` maps to
`TaxonomyAction::FailBeforeInvocation`,
`crates/stage-runner/src/lib.rs:49-64`, and the stage report carries
`pre_invocation_budget_refusal: true`,
`crates/stage-runner/src/lib.rs:369-378`), the next accept attempt was
refused: "already consumed its one-time review-loop grant"
(`crates/salsa-cli/src/main.rs:2360-2365`). Human review-capacity
grants are the scarcest disposition in the loop; burning one on an
environment refusal forces a reject-and-resubmit cycle that discards
converging fix work.

## 2. Required change

Two independently valuable halves; deliver in this order.

1. **Quality-class re-arm lane (gap #77).** After an accountable
   REJECT disposition on an execution whose terminal defects are
   quality-class, `execute --retry` permits one fresh execution of the
   same member from the same converged plan:
   - Defect classification becomes a three-way, fail-closed split in
     the CLI gate: environment-class (`stage-failure (Tooling)`,
     exactly as today), quality-class (defects whose taxonomy token is
     a model/content class — the engine renders the runner's taxonomy
     Debug token, `crates/orchestration/src/execution/wiring.rs:512`,
     so `Substantive` and `Format` — plus defects carrying the
     `review-hold-exhaustion:` marker,
     `crates/orchestration/src/execution/resume.rs:91`), and
     everything else (in-doubt markers, admission refusals, absent
     diagnosis), which continues to refuse both lanes with today's
     legible messages. The classification is one exhaustive function
     with an explicit refusing default: an unrecognized taxonomy
     token re-arms nothing.
   - Both lanes share the existing machinery unchanged: the
     deterministic retry identity (`retry_execution_request_id`,
     `crates/salsa-cli/src/execute.rs:398`), the one-re-arm-per-dead-
     execution lineage guard, the fresh digest-bound approval under
     risk-tiers.v0, and `execution.retry_of` threading
     (`crates/orchestration/src/execution/mod.rs:71`). A quality
     re-arm is a new execution request with a FULL (not extended)
     review-hold budget — it is a fresh code take against the same
     plan, not a continuation of the dead one.
   - Refusal messages distinguish the lanes: an accepted disposition,
     an unresolved escalation, an in-doubt or unclassifiable defect
     each keep (or gain) their own exact message, so the operator
     always learns which invariant refused.
2. **Grants consumed by use, not by arming (gap #79).** A granted
   review loop that fails before its first probabilistic invocation
   returns to the grant balance:
   - The execution engine records, on the escalated terminal of a
     grant-carrying resumed run, an additive measure stating how many
     granted loops were actually exercised (reached a probabilistic
     invocation), derived from durable stage records — the engine
     already knows a pre-invocation death
     (`TaxonomyAction::FailBeforeInvocation` /
     `pre_invocation_budget_refusal`,
     `crates/stage-runner/src/lib.rs:49-64`). No new evidence kinds
     and no schema change: measures are the same additive channel the
     grant itself rides on
     (`crates/orchestration/src/execution/resume.rs:98-99`).
   - `review_loop_grant_consumed`
     (`crates/salsa-cli/src/main.rs:2239`) becomes
     exercised-aware: a grant whose escalated terminal records zero
     exercised loops does not count as consumed. Accepting that
     follow-up escalation (its terminal carries the never-exercised
     grant measure and a pre-invocation defect) re-submits the
     fix-stage resume with the RECORDED grant: no fresh
     `--grant-review-loops` flag is required — the never-exercised
     grant is not a new grant, so the review-hold-exhaustion
     eligibility gate for NEW grants
     (`crates/salsa-cli/src/main.rs:2369-2382`) does not apply to it
     — and if the flag is given it must equal the recorded grant,
     mirroring the existing recorded-grant replay discipline.
     Fail-closed compatibility: a grant-carrying record WITHOUT the
     new measure (every pre-existing record) counts as consumed,
     exactly as today.
   - The escalation narration distinguishes "grant exhausted" (loops
     ran and the take still failed) from "grant never exercised"
     (environment refusal before the first model call), and the
     resolve-time refusal message for a genuinely exhausted grant is
     unchanged.
   - The one-per-request discipline is preserved for exercised
     grants: once any granted loop has run, the grant is spent;
     re-arming the grant never increases
     `MAX_GRANTED_REVIEW_LOOPS`
     (`crates/orchestration/src/execution/resume.rs:94`) and never
     stacks grants.

**Blast radius:** MEDIUM — CLI retry gate and resolve gate, one
additive engine measure, resume-eligibility logic. No schema, policy,
or stage-contract change; the closure layer's disposition model is
untouched. **Rollback:** revert the commit; pre-existing records
carry no new measure and are interpreted exactly as today.

## 3. Acceptance criteria

1. [ ] A rejected escalation whose defects are quality-class re-arms
   via `execute --retry` into a new execution of the same member from
   the same converged plan, carrying `execution.retry_of` and a full
   review-hold budget; a test proves no planning stage re-runs.
2. [ ] The three-way defect classification is tested exhaustively:
   Tooling re-arms (unchanged), Substantive/Format and
   review-hold-exhaustion defects re-arm via the quality lane,
   in-doubt markers, admission refusals, absent diagnosis, and an
   unrecognized taxonomy token all refuse with distinct messages; a
   second re-arm of the same dead execution refuses via the existing
   lineage guard.
3. [ ] A grant-carrying resumed run that dies pre-invocation records
   the exercised-loops measure at zero on its escalated terminal; a
   test drives accept-with-grant → pre-invocation refusal → second
   accept re-submitting the same grant → granted loop runs.
4. [ ] A grant with one or more exercised loops is consumed: the
   second accept refuses with today's exact message; a
   grant-carrying record without the exercised-loops measure (legacy
   shape) is also treated as consumed. Both are tested.
5. [ ] No file under `contracts/schemas/*`, `docs/policies/*`, or any
   other `.lockedfiles` glob is touched; all evidence additions are
   additive measures under existing kinds.
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Re-arming ACCEPTED or unresolved escalations (an accepted
  disposition stands; an unresolved one must be dispositioned first).
- Any change to review-hold budgets, `MAX_GRANTED_REVIEW_LOOPS`, or
  the eligibility gate for NEW grants (the review-hold-exhaustion
  marker requirement on `--grant-review-loops`); re-arming a recorded,
  never-exercised grant is not a new grant.
- Automatic re-arm without an operator verb — both lanes remain
  operator-initiated and accountable.
- Plan-stage clarification resume (MAMBO-5-02's lane) and budget
  reservation lifecycle (MAMBO-5-07's lane).

## 5. Permitted new dependencies

None.
