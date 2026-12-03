# Program 10 — ticket-authoring learnings from the MAMBO-10-02 escalation cycles

**Status:** living document, updated as cycles complete. **Basis:** the
MAMBO-10-02 submission history (eight submissions, 2026-12-03), every
escalation dispositioned on the evidence chain. **Purpose:** distill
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
