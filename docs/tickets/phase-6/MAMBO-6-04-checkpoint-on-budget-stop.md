# MAMBO-6-04 — Checkpoint on budget stop: dead takes keep their work

**Sprint:** 6 · **Priority:** P0 · **Effort:** L · **Status:** MERGED (`43c5dda`)

**Depends on:** MAMBO-6-03 (budget-class re-arm — the consumer of the
checkpoint). Touches `crates/stage-runner/**` (the budget-stop path),
`crates/orchestration/**` (escalation facts, resume), and
`crates/salsa-cli/**` (disposition surfaces; the CLI is a library,
`lib.rs`, with `main.rs` a shim).

**Spec basis:** gap #91 in `docs/enterprise-gap-ledger.md` (two
occurrences) and its operator ruling: "budget exhaustion should
checkpoint, not vaporize." Design sketch from the ledger: on budget
stop the harness commits work-in-progress to the take branch as an
explicitly-marked checkpoint commit (never the stage's attested
output), the escalation carries the checkpoint ref, and an
accept-with-budget-grant disposition resumes the stage over the
checkpoint instead of restarting the take.

## 1. Why

Every budget death to date discarded a healthy workspace: a
near-complete tree at `error_max_turns`, review findings partially
addressed at `MidStageInputCostExceedsRemaining`. The work existed on
disk at death; nothing preserved it, so each recovery re-billed a
from-scratch rebuild of work the factory had already paid for. With
MAMBO-6-03, a budget death re-arms without re-planning but still
rebuilds; this ticket closes the loop so the new attempt starts from
the checkpoint.

## 2. Required change

1. **Checkpoint commit on budget stop.** When the stage supervisor
   stops a probabilistic stage for budget (cost or wall-clock), it
   commits the workspace work-in-progress to the take branch as a
   checkpoint commit before tearing down. The commit is explicitly
   marked as a checkpoint (unambiguous subject prefix, e.g.
   `checkpoint(<stage>): budget stop at $X of $Y`) and is NEVER
   presented as, or confusable with, the stage's attested output: no
   artifact records, no verdict, no evidence of completion derive from
   it. An empty diff checkpoints nothing and says so.
2. **The ref rides the existing escalation.** The budget escalation's
   existing free-form detail carries the checkpoint commit SHA and
   branch so the operator and the resume path can find it. No evidence
   schema change; if the current escalation detail cannot carry a
   line of text, STOP per the escalation path.
3. **Resume over the checkpoint.** When a budget-dead take re-arms
   (MAMBO-6-03 path), the new take's workspace materializes from the
   checkpoint ref instead of a fresh base — the stage's instructions
   and inputs are otherwise identical, and the stage is told, in its
   prompt inputs, that it resumes over its own prior
   work-in-progress with the original goal unchanged. A re-arm whose
   checkpoint ref is missing or unreachable falls back to today's
   fresh-base behavior with a logged, operator-visible note.
4. **Integrity.** The checkpoint path must not break the take-branch
   lifecycle: publication, kill settlement (MAMBO-5-07), and the
   workspace claim logic treat a checkpoint-bearing branch exactly as
   they treat any take branch. A killed-then-settled take's
   checkpoint remains on the branch for forensics; nothing garbage
   collects it in this ticket.
5. **Observability.** The unified pipeline page shows a budget-stopped
   stage attempt with its checkpoint noted (SHA, short form) in the
   existing attempt detail — read-only, no new routes.

## 3. Acceptance criteria

1. [ ] A stage stopped on a simulated budget exhaustion with a dirty
   workspace leaves a checkpoint commit on the take branch, marked
   per §2.1, with no artifact/verdict/evidence records derived from
   it — integration-asserted.
2. [ ] The budget escalation detail carries the checkpoint SHA+branch;
   asserted.
3. [ ] A re-arm of that take materializes the new workspace from the
   checkpoint (a sentinel file written before death is present);
   asserted end-to-end in the harness-level integration suite.
4. [ ] A re-arm with a missing/unreachable checkpoint falls back to
   fresh-base and records the fallback visibly; asserted.
5. [ ] A clean-workspace budget stop produces no checkpoint commit and
   the escalation says so; asserted.
6. [ ] Publication and kill settlement over a checkpoint-bearing
   branch behave byte-identically to a plain branch — existing suites
   green, plus one fixture proving it.
7. [ ] No change under any `.lockedfiles` glob; no evidence-schema
   change.
8. [ ] Full DoD green from `crates/`, plus the stage-runner and
   orchestration `--ignored` suites against compose Postgres.

## 4. Out of scope

- Mid-stage periodic checkpointing (only the budget-stop boundary).
- Checkpoint garbage collection or retention policy.
- Resuming REVIEW stages over checkpoints (review re-runs whole by
  design; only code/fix benefit).
- Any change to budget enforcement thresholds.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: the full DoD plus the `--ignored` suites named above.

## 7. Escalation path

Any apparent need to touch a `.lockedfiles` glob, widen an evidence
schema, or alter the attested-output semantics: STOP and record the
conflict in the lane report instead of working around it.
