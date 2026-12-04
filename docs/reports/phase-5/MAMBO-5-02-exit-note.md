# MAMBO-5-02 exit note — batched clarifications, answer-in-place resume

**Ticket:** MAMBO-5-02 — Batch residual clarifications at revise
exhaustion; answer-in-place resume for plan-gate clarification
escalations (gap #74). Completed on branch `work/mambo-5-02` (based on
main @ 8847681). Code lane only: per the phase-5 README dispatch gate,
nothing here was submitted to the live pipeline (a program-10 run was
in flight); validation is unit + scratch-database integration tests.

## What landed

### Half 1 — batch every residual question at critique exhaustion

- `orchestration::workflow` — when the critique/revise loop exhausts
  its iteration budget, the escalation's defect list now enumerates
  **all** residual `needs-clarification:` findings from the exhausting
  critique: the blocking defect first (verbatim), then one
  `residual-clarification: <finding>` entry per residual, each
  traceable to its finding line. Nothing is discarded.
- Every critique stage invocation carries a deterministic prompt
  instruction (`critique_clarification_instruction`) requiring the
  gate to surface residual clarification needs as non-blocking
  findings, so they exist to batch.
- The planning request envelope is persisted to the CAS at escalation
  time and its digest rides the escalation as a durable measure,
  `request-envelope: sha256:<hex>` — the resume workflow's durable key
  back to the original submission (no in-memory state).

### Half 2 — answer-in-place resume at the plan gate

- `orchestration::plan_resume` (new module) — durable-facts-only
  reconstruction, following the SALSA-3-39 resume precedent and the
  gap-#73 grant lane: `PlanResumeRequest` is `deny_unknown_fields`;
  `plan_resume_facts` rebuilds everything from the evidence chain
  (latest envelope must be an escalated plan-gate clarification), the
  v2 disposition (must carry a `clarification-answers: sha256:<hex>`
  measure citing the stored answers document), and the CAS-stored
  request envelope (digest-verified). Refusals are fail-closed and
  tested: non-clarification escalation, non-escalated run state, a
  second resume on a consumed grant (a prior resolution already
  citing a different answers digest), and unknown-field requests.
- Fresh checkout pin: `checkout::fresh_head_target_ref` re-resolves
  `origin HEAD` and the resume runs against `<repo>@<fresh sha>` — the
  operator commits the ticket amendment; the factory re-reads it (the
  factory never edits tickets).
- `PlanningMachine::resume` re-enters the same planning run at
  ContextSnapshot → Revise (not a fresh submission): the revise stage
  receives the answers document; the terminal record appends to the
  **same** request's evidence chain carrying the
  `resume-basis: HumanVerdict <disposition digest>` measure (shared
  grammar from `execution::resume`) and a `resume-pin: <repo>@<sha>`
  measure recording the fresh pin.
- `PlanResumeWorkflow` registered in `orchestration::serve`, keyed by
  the planning request UUID; `CheckoutEnvironment` carries the
  checkout ref + context budget explicitly (from env at the service
  boundary only), keeping reconstruction deterministic and testable.
- The resumed terminal is recorded through a dedicated `append_resume`
  evidence handler backed by
  `EvidenceStore::append_latest_idempotent`, mirroring the
  `append_program` handler and the execution-resume appends. Review
  finding, fixed before merge: the first cut routed the resumed
  terminal through the plain `append` handler
  (`append_idempotent`), whose idempotency check compares against the
  request's FIRST chain record — by construction the original
  escalated terminal — so every production resume would have executed
  all stages (real model spend) and then died at the append with
  "request already has a different terminal envelope", recording
  nothing. Latest-record semantics admit the resumed terminal while a
  byte-identical replay still converges on the same row
  (crash-recovery preserved). The AC2 integration test now drives the
  full store path: it asserts `append_idempotent` rejects the resumed
  bytes (the old path can never work), `append_latest_idempotent`
  lands them as the chain's latest record, a replay returns the same
  (seq, hash), and `evidence::verify_chain` stays Clean.
- `salsa escalation resolve <id> --decision accept
  --answer-clarifications --document <answers.md>` — flag validation
  first (accept-only, mutually exclusive with `--grant-review-loops`),
  then the SALSA-2-14 resolve flow: CAS-first operator-authored
  answers document, v2 disposition carrying the
  `clarification-answers:` measure, then the plan-resume submission.
  `salsa plan` renders the batched question list; `salsa runs show`
  renders `event=resume` lines.

### Observability (AC5)

- `runs::TimelineEvent::Resume { at, basis, pin }` — harvested from
  the terminal record's `resume-basis:` / `resume-pin:` outcome
  measures (deduplicated, ordered in the §6.4 total order, rank 7).
- Dashboard run detail renders the resume event in the newest-first
  timeline (kind `resume`, fields basis + pin).
- Spend attribution: the resumed segment's stages append to the same
  request id, so spend rolls up to the original request — asserted in
  the AC2 integration test (escalated total + exactly the resumed
  segment's invocations).

## Acceptance criteria

1. ✅ Exhaustion with N>1 residual needs-clarification findings
   escalates with all N questions, blocking first, each traceable —
   unit test
   `critique_exhaustion_batches_residuals_and_carries_the_envelope_measure`
   plus scratch-DB integration test
   `critique_exhaustion_batches_every_residual_clarification` (three
   questions surface where one did; request-envelope measure resolves
   in CAS to the stored submission).
2. ✅ Accept with an answer artifact resumes the same planning run at
   revise against a fresh checkout pin; evidence records the answer
   disposition, resume-basis measure, and new pin — integration test
   `answered_clarification_resumes_the_same_run_at_revise` drives
   question → answer → resume → pass without a second submission
   (same request id; stages ContextSnapshot → Revise → Critique →
   HappyGate → Tickets; pin carries the post-amendment HEAD sha); the
   same test appends the resumed terminal through the evidence store's
   latest-record path and verifies the chain end to end.
3. ✅ Refusal paths tested in `plan_resume` unit tests:
   non-clarification escalation, non-escalated run state, second
   resume on a consumed grant, malformed (unknown-field) request.
4. ✅ No `.lockedfiles` glob touched (`contracts/schemas/*`,
   `docs/policies/*`, `.agent/workflows/*`, `contracts/tests/*` all
   untouched); evidence additions are additive measures and
   CAS artifacts under existing kinds.
5. ✅ Dashboard renders the resume event in the newest-first timeline
   (`detail_resume_events_render_basis_and_pin`); resumed-segment
   spend attributes to the original request (asserted in the AC2
   integration test).
6. ✅ DoD from `crates/`: `cargo fmt --check` clean;
   `cargo clippy --workspace --all-targets -- -D warnings` clean;
   `cargo test --workspace` green (101 suites, 0 failures);
   `cargo test -p runs --test runs_postgres -- --ignored` green
   (11 passed, 0 failed) against a scratch Postgres 16.

## Honest limitations

- Code lane only: no live Restate/Postgres pipeline run exercised the
  resume (production run in flight). The integration tests run the
  real planning machine, evidence store, CAS, and git fixture against
  a scratch database, but ingress wiring is exercised only to the
  workflow-registration boundary.
- Two pre-existing `planning_workflow -- --ignored` failures
  (`happy_path_classifies_accounts_and_persists_every_artifact`,
  `overshooting_spend_records_budget_overshoot_exception`) fail
  identically on clean main @ 8847681 (verified by stashing this
  lane's changes and re-running); they predate this lane and are out
  of scope. Both new integration tests added here pass.
- Operator answers are not auto-applied to ticket text (explicitly
  out of scope): the resume re-reads the repository at the fresh pin;
  the operator owns the amendment commit.
