# Post-mortem: the first greenfield product through the factory (MAMBO-10-01, gaps #88–97)

**Date:** 2026-12-06 · **Author:** architect-delegate · **Status:**
final · **Scope:** program 10's MAMBO-10-01 ticket from first dispatch
through the take aff7ce81 review-gate escalation, and the ten
enterprise gaps (#88–#97) the campaign surfaced.

## 1. Summary

MAMBO-10-01 — a complete AI video-call evaluation prototype
(Next.js product: capture, realtime session, spend accounting,
evaluation pipeline, UI) — was the first greenfield, product-scale
ticket the factory attempted. It was deliberately oversized: one
ticket, one pipeline, an entire product. The factory did not land it
unattended. It took multiple takes across several days, ten recorded
gaps, two contract-budget raises, one enforcement-policy ruling, and
finally an operator-directed out-of-band fix to reach a demoable
state.

That is the correct reading, and it is not a failure story. Every
death was evidence-recorded, attributable, and recoverable in
bounded ways; no silent corruption, no lost audit trail, no
unexplained spend. The factory's safety invariants held under a
workload it was never sized for, and each failure converted into a
ledgered gap with a remedy. The cost of the campaign is the cost of
discovering ten real enterprise gaps with a real workload instead of
a synthetic one.

## 2. Timeline of take deaths

| Take / run | Died at | Cause | Gap |
|---|---|---|---|
| 5f27e7f3 (10-04) | review 2 | review turn-cap exhaustion, defect message led with harness-crash fallout | #88 |
| 7f10111f | review 4 | provider 429s burned the review turn budget | #88 |
| 6a2374cb | review 1 | 60-turn review cap vs whole-product review scope | #88, #89 |
| dfef497d | code | 150-turn cap mid-build, $6.88 of $15 spent | #89 |
| bc2498a4 | fix | 121-turn cap mid-edit | #89 |
| 040ac5d1 | fix | $20 fix budget exhausted mid whole-product hold | #91 |
| aff7ce81 | review 3 | review-loop grant exhausted with 3 findings open | — (escalation, parked) |

The pattern is one cause wearing different masks: **a single ticket
carrying product-scale surface area overloads every per-stage budget
that was sized for incremental work.** Turn caps bound first (gap
#89), then dollar budgets (gap #91), then the review-loop count
(aff7ce81). Raising each limit moved the constraint to the next one.

## 3. The take that converged: aff7ce81

The final take ran the full loop within raised budgets:

- code: $11.86, 27 min, full product build, 192 passing product tests
- review 1: HOLD, 7 blocking findings
- fix 1: $8.73 → review 2: HOLD, 5 findings
- fix 2: $4.02 → review 3: HOLD, 3 findings — loop grant exhausted,
  escalated
- total: $26.27; final verdict 16/18 ACs met

Findings shrank 7 → 5 → 3 monotonically: the loop was converging,
not thrashing. Of the final three, one was a phantom (a workspace
test failure pre-existing at the take's pin, already fixed on main),
leaving two genuine defects (reservation lifetime, out-of-order
frame-ack handling). With the operator's demo deadline, those two
were resolved by a delegated out-of-band fix on a branch cut from the
take's own patch artifacts — recoverable precisely because every fix
attempt's patch is a content-addressed bundle in the evidence store.

The honest accounting: the review gate did its job (every finding was
real or honestly traceable), and the loop budget did its job (it
stopped an expensive cycle and summoned the operator). What failed
was upstream: the first pass should not have produced 7 blocking
findings, and the ticket should not have been one ticket.

## 4. What the campaign measured

**First-pass yield is ~8%** (gap #97): across all execution history,
3 of 39 first reviews returned `go`; 72 fix attempts ran against 41
completed code stages. The budget structure endorsed this — fix ($40)
funded at double code ($20). The factory was shipping through rework
with excellent audit trails.

**Observability debt compounds under stress** (gaps #92, #94, #95,
#96): four separate operator frustrations in one day — planning
stages invisible, queue states in chain jargon, reviewer transcripts
empty (stderr never teed; the Codex harness logs there), completed
stages uninspectable. None lost evidence; all lost the operator.

## 5. Root causes

1. **Ticket shape.** Product-scale work entered as one ticket. The
   program machinery existed; nothing at intake steered toward it
   (gap #90).
2. **Budgets as workload-shape proxies.** Turn caps measured surface
   area, not risk; they killed healthy stages while dollar budgets
   had headroom (gap #89, now ruled: turns are telemetry, cost and
   wall-clock are the enforcement budgets).
3. **No checkpoint on budget death.** Every budget stop vaporized an
   intact workspace and re-billed the rebuild (gaps #91, #93).
4. **The builder never saw the grading standard.** The review rubric
   lived only in the reviewer's instructions; no self-audit was
   mandated before yield (gap #97).
5. **Observability validated per pipeline, not per harness/plane.**
   The stdout-only tee, the in-process planning plane, and the inert
   stage chips were each fine for the path they were built on and
   blind on the next one (gaps #92, #95, #96).

## 6. Remediation map

**Shipped during the campaign:**
- Turn caps set to non-binding sentinel; cost + wall-clock enforce
  (gap #89 ruling, all stage contracts).
- Review contract rescoped for product-scale review (turns/wall/cost
  raised); fix budget raised $20 → $40 (to be rebalanced per #97).
- Resumed-lineage ratification defect fixed (latest-tickets-terminal
  selection, regression-tested).
- MAMBO-5-04: live dashboard progress + plain-language action banners
  (gap #94) — shipped, deployed.
- Gap #95 stderr tee: both pipes interleave into one transcript tail;
  deployed with the 2026-12-06 endpoint restart.

**In flight (delegated lanes, 2026-12-06 release ruling):**
- MAMBO-5-10: stage chips become links; per-stage detail view
  (transcript, verdict, artifacts, findings table); attempt history;
  next-step banner guidance (gap #96).
- MAMBO-5-11: shared review rubric embedded in code/fix instructions
  plus mandated AC-by-AC self-audit before yield (gap #97 remedies
  1–2).

**Queued (priority order):**
1. Gap #92: tee planning-plane gateway calls into stage transcripts.
2. Gap #93 + #88: budget-class re-arm (`--retry` after a recorded
   budget raise) and the bounded `--grant-review-budget` resume.
3. Gap #91: checkpoint-on-budget-stop (commit WIP to the take branch
   as a marked checkpoint; escalation carries the ref).
4. Gap #90: intake-time ticket-shape classifier — deterministic
   heuristic first, local classifier once labeled history exists;
   MAMBO-10-01 is the first labeled "should have been a fleet" case.
5. First-pass-yield KPI on the dashboard; budget rebalance toward the
   first pass once the 5-11 effect is measured.

## 7. Enterprise lessons

1. **Size the work to the machine, or teach the machine to refuse the
   work.** Every gap in the death table traces to one oversized
   ticket. The cheapest fix was never a bigger budget; it was a
   decomposition the system should have demanded at intake.
2. **An adversarial gate makes rework visible, not cheap.** Only
   shift-left reduces cost: the gate's standard belongs in the
   builder's hands before the first token.
3. **Verification deaths are not production deaths.** When a reviewer
   dies over an intact, content-addressed tree, discarding the tree
   buys a second build bill and nothing else. Recovery policy must
   dispatch on stage role.
4. **Budget stops must checkpoint.** Paying twice for the same tree
   is the single largest avoidable cost in the campaign.
5. **Observability is per-harness, per-plane, per-question.**
   "Where is the work now" (dispatcher's question) and "what did the
   gates find" (operator's question) are different views; a dashboard
   answering only the first fails exactly when the operator is most
   stressed.
6. **The evidence chain earned its keep.** Every recovery in this
   campaign — patch extraction from CAS, the out-of-band demo fix,
   the phantom-finding diagnosis, the yield measurement — was
   possible only because every stage result, artifact, and verdict is
   append-only and content-addressed. The same property funds the
   planned flight-recorder UI.
