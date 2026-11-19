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

## E2-02 — SALSA-2-03 planning run escalated at critique (2026-11-19)

**Request:** `01a1f5ec-7209-7c9b-a3b5-670ef92cb836`, evidence seq 18,
hash `097bd458…`. Risk tier T2 (`intake.plan.declared-paths.t2`).
Critique held 3 times; budget used $1.82 of $5.00.

**Final defects (verbatim):**

1. The plan presents a concrete implementation and completion gate while
   leaving migration discovery, lock legality, runtime construction, role
   topology, and test-fixture feasibility unverified.
2. The proposed PostgreSQL `btrim` constraint does not enforce the same
   whitespace rule likely implied by Rust `str::trim`, contradicting the
   claimed shared media-type invariant.
3. `ExistingSizeMismatch` models an effectively unreachable state under
   the proposed API and validation order, adding dead public surface and
   contrived tests.
4. The plan defines validity in terms of verified persisted bytes but
   allows successful `put` to return without verifying those persisted
   bytes.
5. The deterministic concurrency suite exercises only conflict against an
   admin-preinserted row and never tests the real empty-key writer race.
6. The plan unnecessarily performs deliberate corruption in the
   production-schema test table despite already defining an isolated
   corruption fixture.
7. The proposed async-only store API has no verified integration path
   into the existing synchronous CLI.

**Architect analysis:** same failure class as E2-01 — ticket
under-specification plus one architect error: the planning request's
declared targets omitted the `salsa-cli` source, so the planner could
not verify the CLI's runtime model (defect 7) and critique correctly
refused to take it on faith. Defects 2, 4, 5, 6 are design decisions the
ticket should pin down; 1 and 3 are plan-rigor findings the amended
ticket forecloses by specifying the store API surface exactly.

**Disposition — what you're deciding:** whether the architect amends
SALSA-2-03 to specify (a) media-type validation in Rust only, DB
constraint limited to a simple pattern (no duplicated whitespace
semantics), (b) `put` verifies persisted bytes by read-back digest
comparison before returning, (c) the exact error enum (no unreachable
variants), (d) the dual-writer empty-key race test, (e) corruption tests
only against an isolated fixture table, (f) CLI integration via the
existing tokio runtime already used by `verify-chain` — and reruns
planning once with the CLI source included in the declared targets.

**What can go wrong:** ~$2 more planning spend; a third escalation if
still under-specified; over-specification making the plan transcriptive
(acceptable for storage-layer infrastructure).

**Recommendation:** amend and rerun once with corrected targets.

**Operator ruling (2026-11-19):** approved — amend ticket, rerun
planning once with corrected targets.
