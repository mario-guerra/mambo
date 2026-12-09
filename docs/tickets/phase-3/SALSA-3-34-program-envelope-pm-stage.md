# SALSA-3-34 — Program layer: program envelope, epic intake, and PM stage

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** L ·
**Status:** MERGED (`4d02008`) — first of the ADR-0012 chain; dispatch after
SALSA-3-31/3-32 or interleaved at operator discretion.

**Depends on:** SALSA-3-24 (plan execution closure — MERGED),
ADR-0012 ratification by the operator.

**Spec basis:** ADR-0012 (program layer) §Decision items 1–2; gap
ledger row #53; SCOPE.md Amendment A5 (operator ruling 2026-12-02:
launch feature set, PM stage required); `.agent/workflows/pm.md` (the
PRD contract the PM stage must honor).

## 1. Why — the factory has no front door for intent

MAMBO accepts pre-authored tickets only. The operator ruling is
explicit: without a governed path from epic to work, "MAMBO is just an
interesting toy." The first link in that path is product definition —
the PM stage — because decomposition without a PRD yields systems that
are architecture-shaped but not product-oriented. The PRD contract
already exists as a human workflow (`.agent/workflows/pm.md`); this
ticket makes the machine the one that honors it.

## 2. Required change

1. **Program request envelope.** A new top-level request type
   `program` with its own evidence chain: a versioned envelope schema
   (`program-request.v0`) carrying the epic brief (operator-authored
   markdown: problem statement, goals, constraints, budget envelope)
   and intake metadata, following the existing request-envelope
   conventions. Programs appear in `salsa runs` with a distinct kind.
2. **Epic intake command.** `salsa program <epic.md> [--no-watch]`
   submits the epic through the existing intake admission path
   (schema-validated, evidence-narrated, budget-reserved against the
   declared envelope). Refusals are fail-closed with reasons, matching
   `salsa plan` conventions.
3. **PM stage.** A planning-class durable stage consuming a versioned
   `pm` skill derived from `.agent/workflows/pm.md` (pinned by
   `skill_ref.content_hash`, ADR-0003 conventions). Input: the epic
   brief. Output: a PRD artifact in CAS narrated on the program chain,
   structurally containing the five pm.md sections (executive summary,
   problem statement, personas, journeys with friction points,
   P0/P1/P2 requirements with binary acceptance criteria). The
   existing critique → revise loop runs over the PRD before it is
   presented for ratification.
4. **Gate P.** PRD ratification through the existing approvals system
   (reserve/consume semantics): `salsa approve prd <program-id>
   --approver <principal>`. An unratified PRD parks the program;
   rejection with a disposition note re-enters the PM stage with the
   note in context (one bounded retry, then escalate).
5. **Deterministic PRD lint.** A minimal machine check before Gate P:
   the five required sections present, every P0 requirement carries at
   least one binary acceptance criterion (detectable checkbox/MUST
   grammar), budget envelope echoed. Fails closed back to the PM
   stage. This is the gap #46 lesson applied on day one: the contract
   fires at intake, not in review.

## 3. Acceptance criteria

1. [ ] `salsa program examples/epic-sample.md` (a committed sample epic)
   submits, runs the PM stage end-to-end against live models, and
   produces a CAS-stored PRD narrated on the program chain — verified
   by `salsa evidence <program-id>` showing intake, stage, critique,
   and artifact records in hash-chain order.
2. [ ] The PRD lint refuses a fixture PRD missing a section and a fixture
   whose P0 lacks binary criteria (unit tests, table-driven like
   `ticket_lint.rs`).
3. [ ] Gate P: `salsa approve prd` reserves and the program workflow
   consumes exactly one approval; an unapproved program parks and
   `salsa runs show` reports `awaiting-prd-ratification`; rejection
   with a note re-runs the PM stage once with the note present in the
   stage input (asserted in a workflow test).
4. [ ] Budget: PM-stage model spend is attributed to the program id in the
   ledger and bounded by the epic's declared envelope; exceeding it
   escalates, never truncates silently.
5. [ ] Evidence-chain verification (`salsa verify`) passes over a program
   chain; program records interleave with existing kinds without
   breaking consistency checks.
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Architecture and decomposition stages (SALSA-3-35).
- DAG ratification, dispatch, rollup (SALSA-3-36/3-37/3-38).
- Autonomous epic authoring; multi-program scheduling; webhook/issue
  intake for epics (poller-first GitHub intake remains W2 item 4).
- Any change to risk tiers, merge policy, or escalation contracts.

## 5. Permitted new dependencies

None. The envelope schema, intake admission, approvals, critique loop,
CAS, and evidence chain are existing machinery; the pm skill is a
repo-resident versioned artifact, not a crate dependency.
