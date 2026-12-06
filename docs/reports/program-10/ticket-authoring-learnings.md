# Program 10 — ticket-authoring learnings from the MAMBO-10-02 and 10-01 escalation cycles

**Status:** living document, updated as cycles complete. **Basis:** the
MAMBO-10-02 submission history (eight submissions, 2026-12-03) and the
MAMBO-10-01 fresh-run submission history (six submissions, 2026-12-06),
every escalation dispositioned on the evidence chain. **Purpose:** distill
each escalation into a generalizable authoring rule so the rules can be
baked into the ticket-authoring skill and template guidance, and so an
end user authoring a product ticket does not rediscover this friction
one replan at a time.

## 1. The cycle record

| # | Run | Gate | What the gate caught | Root cause class |
|---|-----|------|----------------------|------------------|
| 1 | 01a23ccf | critique | Plan invented Realtime API facts (event names, usage semantics, visual-context flow) | Unverified external-API surface |
| 2 | 01a23d04 | fix (in-doubt) | Fix stage killed by infrastructure (Restate timeout reset, gap #72); not an authoring defect | Platform fault |
| 3 | 01a23d34 | critique | AC3 (unsolicited greeting) unreachable under the pinned "Server VAD only" response-triggering fact; needed one authorized `response.create` | AC/pinned-fact contradiction |
| 4 | 01a23d3e | review (exhaustion) | Four residual defects: fail-open usage schema, null cost treated as under-cutoff, dead retry guard, unrecoverable track loss | Unpinned failure polarity and recovery mechanics |
| 5 | 01a23d57 | critique | Evaluation replay lookup was check-then-act; concurrent duplicates could double-invoke the provider | Unauthorized concurrency mechanism |
| 6 | 01a23d5f | product-clarification | What committed evidence verifies the inherently live criteria (AC3/AC4/AC9)? | Unstated acceptance authority |
| 7 | 01a23d61 | admission (abandoned) | Daily ceiling exhausted by a leaked in-doubt reservation (gap #55 recurrence); not an authoring defect | Platform fault |

Five of seven cycles were authoring gaps; two were platform faults with
their own ledger entries (#71, #72, #55 recurrence). Every authoring
gap was the same shape: the ticket implied a behavior without pinning
it, and a gate refused to let a model invent the missing decision.

## 1b. The MAMBO-10-01 fresh-run record (2026-12-06)

The original 10-01 ticket passed planning on 2026-12-03, hours before
the pre-flight hardening landed. Resubmitting it from scratch against
the hardened gates replayed the whole curriculum in one day:

| # | Run | Gate | What the gate caught | Root cause class |
|---|-----|------|----------------------|------------------|
| 1 | 01a24be9 | product-clarification | Models/pricing undated, mint contract unpinned, acceptance authority unnamed, design language vague (rules 8, 1, 6, 7) | Pre-hardening ticket vs hardened gate |
| 2 | 01a24bf7 | product-clarification | Evaluation-model pricing and token budget; 600 s credential vs 15 min session boundary; evaluation-failure recovery | Budget completeness, limit interaction, recovery |
| 3 | 01a24bfc | product-clarification | Are the live ACs merge-gating, or post-commit operator validation? | Unstated deliverable boundary |
| 4 | 01a24bfd | product-clarification | Exact enforced spend cutoff and the behavior at cutoff | Budget enforcement math |
| 5 | 01a24bff | critique | Plan permitted the builder to stop with a verification-findings commit if no mic correlation path existed | Unpinned wire contract invited an escape hatch |
| 6 | cecd4349 | code (tooling) | Pinned sandbox image absent from the daemon, loopback registry down | Platform fault (image retention) |

Run 01a24c05 then converged and executed. Holds 1–4 shrank 4 → 3 → 1 →
1 defects: the product gate converges when every hold is answered in
ticket text, and it batches its defects (unlike the critique revise
loop, section 4). Every answer for holds 2 and 4 was copied verbatim
from the landed implementation — when a prior build exists, mine it
for the authoritative values instead of re-deriving them.

## 1c. The MAMBO-10-01 afternoon record (2026-12-06, continued)

| # | Run/take | Gate | What the gate caught | Root cause class |
|---|----------|------|----------------------|------------------|
| 7 | 01a24c56 | happy-gate | Operator clarification answers invented a "mandatory 600 s teardown" the ticket never ruled; the gate caught the contradiction | Invented fact in an operator answer |
| 8 | 01a24c63 | commit-only-lint | False positive on "do not commit a report-only or partial implementation" | Platform fault (lint over-match) |
| 9 | bc2498a4 | fix (killed) | Harness `error_max_turns` at 121 turns mid-edit | Platform policy (turn cap as threshold) |
| 10 | 040ac5d1 | fix (killed) | Gateway `MidStageInputCostExceedsRemaining` at $15.56 of $20 | Contract budget vs ticket size |
| 11 | 01a24ce7 | commit-only-lint | False positive on artifact-hygiene clause ("do not commit … recordings, transcripts") | Platform fault (lint over-match) |
| 12 | 01a24cee | critique | Phase-0 source verification impossible: the plan asserts facts about existing `products/video-call-evaluation/` source the planning stages cannot see | Brownfield baseline unstated |

Cycle 12 resolved via the first live `--answer-clarifications` use on
a critique terminal: the answer pinned the product tree digest as the
authoritative snapshot and delegated assumption verification to the
execution checkout as a mandatory first step. The run resumed at
revise and converged without a replan. Cycle 7 is the operator-side
mirror of rule 1: answers to clarifications are ticket text and are
held to the same standard — every fact mined from the ticket, the
landed implementation, or dated provider references, never derived
fresh under time pressure. Cycles 9–10 were not authoring defects but
exposed a sizing truth recorded as rule 14.

## 2. The authoring rules (candidate skill content)

Each rule is phrased as the pre-flight question an author (or the
ticket-drafting skill) must answer before submission.

1. **Verified external facts.** For every external API the product
   integrates, pin the exact event names, payload shapes, usage/billing
   semantics, and constraints the implementation will touch, each
   marked verified-against-reference with a date. Test: could the
   planner need an external fact not written in the ticket? If yes,
   the critique gate will either hold on an invention or ask.
   (Cycle 1.)
2. **AC reachability.** Walk every acceptance criterion against the
   pinned facts and prohibitions and confirm a conforming
   implementation can actually satisfy it. Any AC that requires an
   exception to a pinned rule gets an explicit scoped authorization
   (what, where, how many times, counted against which budget).
   (Cycle 3 — the greeting needed one `response.create` the ticket
   prohibited.)
3. **Failure polarity.** For every enforcement mechanism (caps,
   budgets, validation, quotas), state the failure direction: what
   happens on an unknown input, a failed computation, a null. If the
   mechanism protects money or safety, it fails closed and the ticket
   says so. Silence reads as fail-open to a code model. (Cycle 4 —
   an unknown usage dimension nulled the cost estimate and disabled
   the spend cutoff.)
4. **Recovery completeness.** Every pause, retry, reconnect, or error
   control named in the UI or flows gets its full state machine:
   what re-arms it, what clears its guards, what the user can do from
   the degraded state. A control that cannot complete its round trip
   is a review hold. (Cycle 4 — dead retry flag, unrecoverable track
   loss.)
5. **Concurrency authority.** Any claim shaped like "exactly once",
   "idempotent", "replay-safe", or "retry" names the serialization
   mechanism the implementation is authorized to use (and its scope:
   in-process, per-session, distributed). A model told to be
   exactly-once but given no mechanism will write check-then-act.
   (Cycle 5.)
6. **Acceptance authority.** Every AC names how it is verified: by the
   committed offline test suite, by a deterministic check, or by
   operator acceptance after delivery. Criteria that are inherently
   live (real calls, real cost, human perception) are split: mechanics
   verified offline, live validation explicitly assigned to the
   operator, and committed live-call artifacts explicitly forbidden.
   (Cycle 6.)
7. **Design language.** Product tickets carry a binding style section
   or reference a design system; functional ACs alone converge on
   model-default styling. (Gap #70; learned on 10-01, applied in
   10-02 section 3 item 6.)
8. **Pinned models and budget.** Name the exact models, their override
   variables, the pricing snapshot and date, and the cost calculation
   the ACs depend on. "Operator will choose later" guarantees a
   clarification escalation. (Learned before cycle 1, baked into
   section 2.4.)
9. **Budget enforcement math.** A cost-maximum AC is not pinned until
   the ticket states the enforced numeric cutoff, the headroom between
   cutoff and maximum with the bound that makes the headroom
   sufficient (per-response and per-attempt output caps), which priced
   dimensions count against it (including every retry), and the
   required behavior when the cutoff is reached mid-flow. "Maximum
   $5" alone is a question, not a pin. (10-01 fresh-run hold 4.)
10. **Deliverable boundary.** Beyond naming each AC's verifier
    (rule 6), state in one sentence what the committed deliverable
    is — e.g. the application, its offline test coverage, and the
    README live-validation checklist — and that live execution of the
    checklist is post-commit operator acceptance, never a merge-gating
    criterion. The gate asks whenever the boundary is implied rather
    than written. (10-01 fresh-run hold 3.)
11. **Wire contracts are unconditional.** Every transport path an AC
    depends on (e.g. microphone audio over the WebRTC call) is pinned
    as a dated, live-verified fact together with its observable
    correlation events, and the ticket states the requirement is
    unconditional. Left open, the planner invents a conditional
    "verify, then stop and report findings" branch and treats a known
    AC failure as completion — which the critique gate then rejects.
    (10-01 fresh-run hold 5.)
12. **Limit interactions.** Whenever two pinned limits can interact
    (a 600 s credential TTL inside a 15 min session cap), rule the
    behavior at the boundary explicitly: which limit wins, what state
    the user lands in, and what re-arms the flow. Two individually
    pinned numbers with an unruled intersection still cost a hold.
    (10-01 fresh-run hold 2.)

13. **Brownfield baseline.** When the product directory already exists,
    the ticket states so, names the authoritative baseline (the pinned
    commit; the product tree digest when precision matters), and
    assigns where source-level verification of current-state claims
    happens: planning stages see the ticket and factory context, not
    the product tree, so any claim about existing source must either
    ride the ticket as a dated verified fact or be delegated to the
    implementing member as a mandatory verify-at-checkout first step
    with divergence as a blocking defect. Left unstated, the critique
    gate holds on unverifiable Phase-0 claims. (Afternoon cycle 12.)
14. **Right-sizing.** A ticket whose implementation plausibly exceeds
    one stage contract's budget envelope (a whole-product greenfield
    build in one member) is split into a program of member tickets
    before submission. Budget deaths mid-take cost the full build
    price; splitting is strictly cheaper. (Afternoon cycles 9–10;
    gap #90 records the platform-side classifier remedy.)

The 10-01 fresh run also demonstrated the payoff of the inverse move:
two rulings pinned preemptively (usage-measurement event names,
concurrency authority) were never challenged across any hold. Each
reactive answer costs a full planning run; the complete rule-by-rule
self-audit before first submission is strictly cheaper.

## 3. Platform learnings (tracked in the enterprise gap ledger)

- #55 (recurrence 2026-12-03): reservations without first-class rows
  cannot be released when a stage dies in-doubt; ceiling relief is the
  only remedy.
- #67: escalation links render the policy artifact ("T0") instead of
  the reason; operators triage blind.
- #70: no default house style; design direction must ride the ticket.
- #71: infrastructure-caused in-doubt has no re-arm; replan is charged
  for a platform fault.
- #72: service config as mutable admin state (remediated: manifest-
  declared timeouts, commit cd783c9).
- #73: review loop budget is a frozen global with no grant path
  (remediation in progress: operator-granted fix-stage resume).
- Candidate (this document, section 4): plan-stage gates surface one
  question per exhaustion; each answer costs a full replan.
- Candidate (2026-12-06): the pinned plane-a sandbox image can vanish
  from the local daemon (prune, engine crash) while the loopback
  registry is torn down by design; the first execution after the loss
  dies at sandbox launch. `mambo execute --retry` (gap #62) re-arms
  cleanly after `infra/plane-a/build.sh`, which reproduced the exact
  pinned digest from cache — but image retention has no guard.
- #56 lint v3 (2026-12-06 afternoon): the commit-only lint killed two
  runs on scoped-hygiene prose; rewritten to flag only blanket
  prohibitions (empty or totality-object continuations).
- #89/#91 (2026-12-06 rulings): turn counts are telemetry, never
  thresholds (contracts carry a non-binding sentinel); budget
  exhaustion must checkpoint work, not vaporize it.
- #93: budget-class take deaths cannot re-arm the converged plan
  (`--retry` is Tooling-only), forcing full resubmits that re-bill
  planning and completed builds.
- #94: queue states are evidence-chain jargon; `awaiting-ratification`
  does not tell the operator an action is owed. Plus a same-day fix:
  plan-terminal selection assumed the first evidence record, which an
  answer-clarifications resume violates (fixed, regression-tested).

## 4. The serial-clarification cost shape

Cycles 1, 3, 5, and 6 each burned a full planning run to surface one
question. The revise loop converges on everything except the hardest
residual defect, exhausts, and reports only that one; the next
submission finds the next one. Two platform remediations would
collapse this cost:

1. **Batch residual questions at exhaustion**: when revise exhausts,
   the critique emits every open question it still holds, not only the
   blocking one.
2. **Answer-in-place**: a clarification escalation accepts an operator
   answer as a disposition artifact and resumes the same planning run
   against the amended ticket, instead of requiring reject + replan.

Both belong in a platform ticket; neither blocks 10-02.

Status after the 10-01 fresh run (2026-12-06): the product gate
batches its defects (holds 1 and 2 carried four and three defects),
so remediation 1 is effectively delivered for product-clarification
holds. Remediation 2 landed as `--answer-clarifications` (gap #74)
but applies only to critique-gate terminals whose defects carry the
needs-clarification marker; hold 5 was a hard critique rejection and
did not qualify, so reject + amend + replan remains the only path for
critique verdicts and for all product-clarification holds. Extending
answer-in-place to the product gate is the remaining candidate.

Afternoon update (2026-12-06): `--answer-clarifications` had its first
live success on a qualifying critique terminal (run 01a24cee, cycle
12): answered in place, resumed at revise, converged in one pass, and
the resumed plan dispatched to execution after the plan-terminal
selection fix. The lever works as designed when the defect carries the
needs-clarification marker.
