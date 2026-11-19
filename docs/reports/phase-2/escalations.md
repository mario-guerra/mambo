# Phase 2 escalations

Escalations route to the operator (D4 amendment, 2026-11-20). The
architect prepares a plain-language disposition and recommendation;
every ruling is the operator's.

## E2-01 — SALSA-2-01 planning run escalated at critique (2026-11-19)

**Request:** `01a1f5e5-0553-7aba-a020-ddf24b75ab07`, evidence seq 17,
hash `b6ffd1a6…`. Risk tier T3 (intake rule `intake.plan.locked-path` —
targets include locked schema globs; human approval was already
required). Critique held 3 times; budget used $1.97 of $5.00.

**Final defects (verbatim):**

1. The proposed stable `artifact_id` contradicts the ratified
   "referenced everywhere else only by digest" architecture and lacks
   allocation, scope, and reuse semantics.
2. The plan calls v1 execution-only while leaving planning-stage names
   potentially legal, so the key scope restriction is not structurally
   defined.
3. The plan lacks a complete field-level v0→v1 delta, leaving major
   schema and type decisions to the implementer.
4. Self-approval rejection relies on exact string equality while the
   principal representation and canonicalization rules remain
   unresolved.
5. The `execution.actor` definition conflates performer and accountable
   party, making the self-approval rule semantically bypassable.
6. Production structural validation feasibility and ownership remain
   unresolved, so the central admission path cannot yet be implemented
   as planned.

**Architect analysis:** the critique gate caught real under-specification,
and most of it originates in the ticket, not the plan. The ticket left
the v1 schema design to the planner; the planner improvised (stable
artifact IDs) and collided with the ratified digest-only architecture.
Defects 3, 4, 6 are ticket gaps; 1, 2, 5 are plan inventions the ticket
failed to foreclose.

**Disposition — what you're deciding:** whether the architect amends
SALSA-2-01 to pin down (a) digest-only artifact references, (b) a
structural execution-stage discriminator, (c) the complete field-level
v0→v1 delta, (d) principal canonicalization aligned with the 2-06
identity config, (e) performer/accountable-party split for the
self-approval rule, (f) validation ownership on both `append` and
`append_idempotent` — then reruns planning once.

**What can go wrong:** an over-specified ticket turns the planning run
into a transcription exercise (acceptable for a frozen-contract schema
ticket — contracts are supposed to be architect-specified); another
~$2 of planning spend; a second escalation if the amendment still
under-specifies.

**Recommendation:** amend and rerun once.

**Operator ruling (2026-11-19):** approved — amend ticket, rerun
planning once.
