# MAMBO-5-02 — Batch residual clarifications at revise exhaustion; answer-in-place resume for plan-gate clarification escalations

**Sprint:** 5 · **Priority:** P2 · **Effort:** L · **Status:**
MERGED (`d91f603`) (dispatch gated: per the phase-5 README, nothing in this
phase dispatches while program 10 has a run in flight)

**Depends on:** nothing in-phase. Sibling precedents it must follow,
not fork: SALSA-3-39 (test-stage resume on ACCEPT: durable-facts-only
reconstruction, `resume_basis_measure` grammar, deny_unknown_fields
request types) and the gap-#73 review-grant lane (grant recorded as a
measure on the disposition, resume keyed by request UUID).

**Spec basis:** gap-ledger #74;
`docs/reports/program-10/ticket-authoring-learnings.md` §4 (the
serial-clarification cost record: four plan-gate questions surfaced
one per run across 01a23ccf, 01a23d34, 01a23d57, 01a23d5f, each
costing a replan); frozen contracts and schemas conform-to, never
change: if any part of this design requires editing
`contracts/schemas/*` or `docs/policies/*`, STOP and escalate per the
standing invariants.

## 1. Why

Plan-stage gates interrogate one question per deposition and bill per
deposition. The critique/revise loop converges on all but the hardest
residual defects, exhausts its iteration budget, and reports only the
single blocking question; the operator answers it, rejects, resubmits,
and pays a full replan to discover the next question. MAMBO-10-02
paid this tax four times. The gate already holds its full residual
finding set at exhaustion; discarding all but one is pure waste. And
an operator's answer is an amendment to the ticket, not a reason to
re-derive the entire plan from scratch.

## 2. Required change

Two independently valuable halves; deliver in this order.

1. **Batch residual questions at exhaustion (cheap half):** when the
   critique/revise loop exhausts its iteration budget with
   needs-clarification findings outstanding, the escalation payload
   carries EVERY residual open question from the final iteration's
   findings, not only the first/blocking one. Ordering: blocking
   first, then the rest, each tagged with the finding it derives
   from. No new evidence kinds: the existing escalation defect shape
   carries the findings digest today; the change is in what the final
   findings artifact enumerates and what the escalation summary
   surfaces. Existing single-question payloads remain valid (additive
   change, no schema edits).
2. **Answer-in-place resume (structural half):** a plan-gate
   clarification escalation resolved with `--decision accept` plus an
   operator answer artifact resumes the SAME planning run instead of
   requiring reject-and-resubmit:
   - The CLI gains an answer path on `mambo escalation resolve`
     (plan-gate clarification escalations only) that records the
     operator's answers as a disposition artifact and emits a
     resume-basis measure naming it, mirroring the SALSA-3-39 /
     gap-#73 grammar.
   - Resume re-pins the checkout (the answer is only durable once the
     operator has committed the ticket amendment; the resume MUST see
     the amended ticket, so the basis is a fresh pin at repo HEAD,
     recorded in evidence) and re-enters the planning workflow at the
     revise stage with the answered findings marked resolved-by-
     operator, under a fresh iteration budget of the contract's
     configured size.
   - Reconstruction uses durable facts only (evidence records and
     artifacts), keyed by the original request UUID; request types
     use deny_unknown_fields; a resume is refused if the escalation
     is not a plan-gate clarification, if the run is not in the
     escalated state, or if a resume for that request already
     consumed its grant (one resume per escalation).
3. **Spend truthfulness:** the resumed run's spend attributes to the
   same request; the dashboard run detail shows the resume as a
   timeline event (newest-first ordering preserved). No reservation
   machinery changes (gap #55 is out of scope).

**Blast radius:** MEDIUM — orchestration planning workflow, CLI,
evidence grammar additions (additive), dashboard timeline rendering.
**Rollback:** revert the commit; in-flight resumed runs complete or
escalate under existing paths; no stored-data migration.

## 3. Acceptance criteria

1. [ ] An exhaustion with N>1 residual needs-clarification findings
   produces an escalation whose decoded payload enumerates all N
   questions, blocking first, each traceable to its finding; a test
   proves N questions surface where today exactly one does.
2. [ ] Accepting a plan-gate clarification escalation with an answer
   artifact resumes the same planning run at revise against a fresh
   checkout pin; evidence records the answer disposition, the
   resume-basis measure, and the new pin; a test drives
   question → answer → resume → pass without a second submission.
3. [ ] Resume refusal paths are tested: non-clarification escalation,
   non-escalated run state, second resume attempt on a consumed
   grant, and a malformed (unknown-field) resume request.
4. [ ] No file under `contracts/schemas/*`, `docs/policies/*`, or any
   other `.lockedfiles` glob is touched; evidence additions are
   additive measures/artifacts under existing kinds.
5. [ ] Dashboard run detail renders the resume event in the
   newest-first timeline; spend for the resumed segment attributes to
   the original request.
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`,
   plus the runs Postgres integration suite
   (`cargo test -p runs --test runs_postgres -- --ignored`).

## 4. Out of scope

- Execution-side review-grant resume (gap #73, separate lane).
- Reservation/settlement lifecycle fixes (gap #55).
- Any schema, policy, or stage-contract-shape change; any change to
  how non-clarification escalations resolve.
- Auto-applying operator answers to the ticket text (the operator
  commits the amendment; the factory never edits tickets).

## 5. Permitted new dependencies

None.
