# MAMBO-6-05 — First-pass yield: give the coder the rubric, track the KPI

**Sprint:** 6 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`9e13421`)
**T3 GATE:** this ticket edits `.agent/workflows/stage-code.md` and
`.agent/workflows/stage-fix.md`, which are `.lockedfiles` globs.
It must not dispatch until the operator's explicit approval is
recorded here. **Operator approval:** APPROVED — operator directive,
2026-12-07, scope limited to the rubric-read instruction and the
mandatory closing self-audit in `stage-code.md` and `stage-fix.md`;
`stage-review.md` untouched.

**Depends on:** nothing in flight. Touches `.agent/workflows/
stage-code.md` and `stage-fix.md` (T3, see gate), the matching
`skill_ref.content_hash` fields in `contracts/stages/code.v0.json` and
`fix.v0.json` (not locked), a new rubric document, and
`crates/dashboard/**` for the KPI tile.

**Spec basis:** gap #97 in `docs/enterprise-gap-ledger.md` — "First-pass
yield is ~8%: the factory ships through rework" — remedies 1 and 5.
Measured: of 39 takes reaching review, 3 first verdicts were `go`;
72 fix attempts ran against 41 completed code stages. Diagnosis #1:
the coder never sees the grading rubric. Diagnosis #2: no mandated
self-audit before yield.

## 1. Why

An adversarial independent review gate makes rework visible, not
cheap. The reviewer applies a conformance standard (fail-closed
posture, typed states, settlement identity, bounds) that the code
stage's instructions never state — the coder is graded against
criteria it was never given. Shift-left is the only lever that reduces
cost, and first-pass yield must be a tracked KPI or the pipeline
silently stays a rework loop with good audit trails.

## 2. Required change

1. **One rubric, two readers.** Extract the conformance standard the
   review stage actually applies (read `.agent/workflows/
   stage-review.md` — do not modify it) into a standalone rubric
   document, `docs/rubrics/code-review-rubric.v1.md`: the checkable
   standard, phrased as assertions a builder can self-verify (e.g.,
   "every external input validated at the boundary", "no silent
   fallbacks: failures are typed and surfaced", "settlement/identity
   invariants named in the ticket are asserted in tests"). The review
   workflow continues to govern the reviewer; the rubric must be a
   faithful extraction, not a new standard — divergence is an
   escalation, not a judgment call.
2. **The code stage reads the rubric before building** (T3-gated
   edit): `stage-code.md` gains (a) an instruction to read the rubric
   document before writing code, and (b) a mandatory closing
   self-audit — an AC-by-AC pass over the ticket's acceptance
   criteria AND a rubric pass, written into the stage's final summary
   before yield. The stage may not yield while any self-audit item is
   unaddressed or unexplained.
3. **The fix stage closes the same loop** (T3-gated edit):
   `stage-fix.md` gains the rubric read and requires the closing
   summary to map each review finding to its fix and re-run the
   self-audit over touched areas.
4. **Content hashes follow.** `contracts/stages/code.v0.json` and
   `fix.v0.json` carry `skill_ref.content_hash` over the workflow
   files; recompute and update them in the same commit so the
   registry stays consistent. Any other mechanism that pins those
   hashes (tests, embedded registries) is updated the same way.
5. **First-pass yield on the dashboard.** The runs index (or its
   stats header) gains a standing KPI: first-pass yield = share of
   execution runs whose FIRST review verdict was `go`, computed from
   `execution_operations` over all history, rendered as "first-pass
   yield: X% (N of M first reviews)". SELECT-only, no new routes, no
   schema change.

## 3. Acceptance criteria

1. [ ] `docs/rubrics/code-review-rubric.v1.md` exists and every
   normative clause in it traces to the review workflow's standard
   (cite the source section per clause in an appendix).
2. [ ] `stage-code.md` and `stage-fix.md` carry the rubric read and
   the mandatory closing self-audit; the diff touches nothing else in
   those files; operator approval is recorded in this ticket before
   the lane commits.
3. [ ] Both stage contracts' `skill_ref.content_hash` match the new
   file contents; whatever test enforces hash consistency is green.
4. [ ] The dashboard KPI renders the historical figure correctly on a
   fixture with known first-verdict history — asserted in the
   dashboard Postgres suite.
5. [ ] No change to `stage-review.md`, no change to any schema, no
   change to budgets (rebalancing is gap #97 remedy 4, out of scope).
6. [ ] Full DoD green from `crates/`, plus
   `cargo test -p dashboard -- --ignored` against compose Postgres.

## 4. Out of scope

- Machine-checkable AC assertions in-stage (remedy 2) — future ticket.
- Ticket right-sizing / the gap #90 classifier (remedy 3).
- Budget rebalancing (remedy 4).
- Any edit to `stage-review.md` — the reviewer's independence includes
  its instructions.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: the full DoD plus
`cargo test -p dashboard -- --ignored` against compose Postgres.
The real validation is longitudinal: first-pass yield is now on the
dashboard, and the next N pipelines move it or they don't.

## 7. Escalation path

The T3 gate above is the escalation path for the locked-file edits: no
dispatch, no commit, until the operator approval line in this ticket
reads APPROVED with a date. Any OTHER locked-file contact: STOP and
record the conflict in the lane report.
