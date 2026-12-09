# SALSA-3-45 — Budget-dead review recovery: honest attribution and a bounded review-budget grant

**Sprint:** 3 / W3 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`42a495a`)

**Depends on:** the landed gap-#73 grant machinery
(`crates/orchestration/src/execution/resume.rs`). Touches
`crates/stage-runner/src/execution.rs`,
`crates/orchestration/src/execution/{machine,resume,wiring}.rs`,
`crates/salsa-cli/src/main.rs`, `crates/consistency/src/execution.rs`.
No schema, ADR, or policy file changes.

**Spec basis:** gap #88 (`docs/enterprise-gap-ledger.md`), live run
5f27e7f3-1fc3-7015-918f-785eb613e94d (evidence seq 347-351).

## 1. Why

Run 5f27e7f3 was converging — review-1 HOLD with four minor findings,
fix stage addressed them — when the second review exhausted its turn
cap. Two failures followed, neither about the code under review:

1. **Attribution.** The terminal defect read `stage-failure
   (BudgetTurnCap): agent exited with 1: … codex_core::session: failed
   to record rollout items: thread not found`. The quoted stderr is
   downstream fallout of mid-session credential revocation, not the
   cause. The operator had to read stage-runner source to learn the
   review simply ran out of turns. Evidence that requires source-diving
   to interpret fails the system's own standard.
2. **Recovery.** No surgical path exists for a budget-dead review
   stage: `--grant-review-loops` requires the review-hold-exhaustion
   marker, `--retry` requires the Tooling taxonomy, and a bare accept
   would publish a tree whose final review never returned GO. The only
   honest disposition was reject + full resubmit, discarding a $3.62
   run whose built, content-addressed tree was intact. Budget
   exhaustion in a verification stage is categorically different from
   a dispatch-time budget refusal (gap #85's subject): the work
   product exists; only the judgment is missing.

## 2. Required change

### Part A — budget-terminal defect messages lead with the cause

In `crates/stage-runner/src/execution.rs`, when a probabilistic stage
fails and the gateway recorded a budget stop, the `ExecutionFailure`
message MUST lead with the budget stop kind and the recorded
consumption (requests served; tokens if available), demoting the
stderr tail to a clearly labeled secondary detail, e.g.:

```
turn cap exceeded after N gateway requests; agent exit 1; stderr tail: …
```

The taxonomy mapping itself is already correct and does not change.

### Part B — bounded review-budget grant (mirror of gap #73)

A new resume path in `resume.rs`, CLI-exposed as
`mambo escalation resolve <id> --decision accept
--grant-review-budget`, valid ONLY when ALL hold:

1. The escalation is an escalated execute terminal at the `review`
   gate.
2. Its defects carry a budget-stop taxonomy marker from the review
   stage itself (`BudgetTurnCap` or `BudgetWallTimeCap`), NOT a
   review-hold-exhaustion marker and NOT a code/fix-stage failure.
3. No prior review-budget grant exists for the request (one per
   request, same single-grant evidence rule as gap #73; a
   review-budget grant and a review-loop grant are independently
   capped at one each).

Effect: resume the SAME take at the review stage over the same pinned
artifacts and same fix output, with the review stage's turn and
wall-time caps extended by a fixed factor of 1.5 (fail-closed,
non-configurable in v1). The grant is recorded as an evidence measure
`granted-review-budget: 1.5x` citing the disposition digest,
mirroring the `granted-review-loops` grammar. If the extended review
also dies on budget, the escalation re-fires and is NOT grantable
again.

### Part C — guards unchanged elsewhere

Dispatch-time budget refusals (admission, first-call, daily ceiling)
remain never re-armable. `--grant-review-loops` semantics are
untouched. Consistency checks (`crates/consistency`) learn the new
measure grammar so a granted resume chains verifiably.

## 3. Acceptance criteria

1. [ ] Unit test: a review-stage failure with a recorded
   `TurnCapExceeded` produces a defect message beginning with the
   budget cause and request count, with stderr demoted; a failure
   with no budget stop is unchanged.
2. [ ] Machine test: accept + `--grant-review-budget` on a qualifying
   escalation resumes at review with 1.5x caps and records the
   `granted-review-budget` measure citing the disposition digest.
3. [ ] Refusal tests: the grant is refused on (a) a
   review-hold-exhaustion escalation, (b) a code-stage budget
   failure, (c) a second grant attempt on the same request, (d)
   `--decision reject`.
4. [ ] Combined-cap test: a request may receive at most one
   review-loop grant AND at most one review-budget grant; both
   refusals fire independently.
5. [ ] Consistency check accepts a chain containing the new measure
   and rejects a resume lacking its citing disposition.
6. [ ] CLI help documents the new flag with its exact validity
   conditions.

## 4. Out of scope

- Any re-arming of dispatch-time budget refusals.
- Configurable extension factors, multi-grant budgets, or operator-
  chosen cap values.
- Changes to taxonomy enums, evidence schemas, or policy documents.
- The review-stage default cap sizing (observe first; a second
  review over a fix diff may deserve a larger default, but that is a
  config decision for later evidence).

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace`.
