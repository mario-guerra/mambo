# MAMBO-6-01 — Planning-plane live transcripts: tee the gateway boundary

**Sprint:** 6 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (`071db26`)

**Depends on:** nothing in flight. Touches `crates/orchestration/**`
(the invoker seam and the existing transcript writer) and, only if a
label needs it, read-only presentation in `crates/dashboard/**`.

**Spec basis:** gap #92 in `docs/enterprise-gap-ledger.md` — "Planning
plane is invisible at runtime; execution streams, planning doesn't,"
with its committed remedy: tee every gateway request/response pair at
the invoker boundary into `stage_transcripts` keyed by
`(request_id, stage_id)`. ADR-0002 stands: transcripts are
observability, not evidence.

## 1. Why

Execution stages run as harness processes under the stage-runner
supervisor, which streams stdout/stderr into `stage_transcripts`
(SALSA-3-42, gap #95 two-pipe tee). Planning stages run in-process via
synchronous gateway calls (`LandedGatewayInvoker`,
`crates/orchestration/src/lib.rs`), so no stream exists and nothing
reaches the table. The operator has watched planning runs die with no
live view of what any stage was doing. The dashboard's transcript UI,
role badges, and the MAMBO-5-12 unified pipeline page already render
whatever appears in `stage_transcripts` — the missing piece is purely
the producer.

## 2. Required change

1. **Tee at the invoker boundary.** Every gateway request/response
   pair a planning stage makes is appended to `stage_transcripts`
   keyed by `(request_id, stage_id)`, through the SAME write path the
   execution tee uses (`crates/orchestration/src/execution/
   transcripts.rs`) so redaction and the byte budget apply identically.
   Request and response are separate rows in monotonic `seq` order,
   labeled so the UI can distinguish them (reuse whatever
   stream/role labeling the existing rows carry; do not invent a new
   schema — the table is already deployed and its shape is frozen for
   this ticket).
2. **Every planning stage, no opt-in list.** intake-classify,
   prd-lint, architect, critique, revise, pm, tickets, happy-gate,
   product — anything invoked through the gateway writes transcript
   rows. A stage that makes zero gateway calls writes zero rows; that
   is honest and acceptable.
3. **Failure isolation.** A transcript write failure must never fail
   the planning stage: log and continue (same posture as the
   execution tee). The reverse also holds: a failed gateway call still
   records its request row and whatever error detail the response row
   can carry.
4. **Dashboard.** The unified pipeline page (MAMBO-5-12) and the
   per-stage drill-down (MAMBO-5-10) render planning-stage transcripts
   through the existing transcript UI. Expected outcome is zero or
   near-zero template work; if a plane label or empty-state line needs
   adjusting, that is in scope, new routes are not.
5. **Evidence untouched.** No evidence records, schemas, or artifact
   flows change. Transcript capture remains observability; artifacts
   remain the evidence (ADR-0002).

## 3. Acceptance criteria

1. [ ] A planning run against the stub/test gateway produces
   `stage_transcripts` rows for each invoked planning stage, keyed by
   `(request_id, stage_id)`, with request and response rows in
   monotonic `seq` order — asserted by a Postgres integration test
   following the existing `--ignored` gating convention
   (`crates/orchestration/tests/transcript_postgres.rs` shows the
   pattern).
2. [ ] Redaction and the byte budget demonstrably apply: a fixture
   with an over-budget and a redactable payload shows the same
   treatment the execution tee gives them.
3. [ ] A transcript write failure (e.g., closed pool) does not fail
   the stage — unit or integration test proves the stage result is
   unchanged.
4. [ ] The dashboard renders a planning stage's transcript on the
   unified page and the per-stage drill-down for a fixture run
   (dashboard Postgres suite extends by at most small assertions on
   existing views; no new routes).
5. [ ] No change under `contracts/schemas/`, `docs/policies/`,
   `docs/architecture/adr/`, or any other `.lockedfiles` glob.
6. [ ] Full DoD green from `crates/`, plus
   `cargo test -p orchestration -- --ignored` and
   `cargo test -p dashboard -- --ignored` against compose Postgres.

## 4. Out of scope

- Streaming/SSE; the existing poll-based live window is the consumer.
- Planning-stage harness extraction or any change to how planning
  stages execute.
- The gap #90 ticket-shape classifier (sequenced after this ships).
- Evidence or schema changes of any kind.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: the full DoD plus the two `--ignored` Postgres suites
named above. Manual smoke: submit a docs-only plan against the compose
stack, open the run's unified page mid-flight, and watch planning-stage
transcript rows appear without refresh archaeology.

## 7. Escalation path

Any apparent need to touch a `.lockedfiles` glob, widen the
`stage_transcripts` schema, or add a dependency: STOP and record the
conflict in the lane report instead of working around it.
