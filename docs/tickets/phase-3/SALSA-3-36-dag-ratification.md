# SALSA-3-36 — Program layer: Gate D — DAG ratification and ticket publication

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** M ·
**Status:** CUT (split into MAMBO-3-46, MAMBO-3-47, MAMBO-3-48 after
the code-stage builder escalated this ticket Substantive as an XL
single-commit member — execution 8b163679, evidence seq 445; the §0
intake clarifications carry over verbatim into all three splits).

**Depends on:** SALSA-3-35 (decomposition artifact + DAG manifest —
this gate's input).

**Spec basis:** ADR-0012 §Decision item 5; gap ledger row #53; the
existing happy-gate and approvals machinery (reserve/consume
semantics); SCOPE.md Amendment A5.

## 0. Intake clarifications (operator/mario-guerra, 2026-12-08)

1. **Approver authorization.** `approve dag` enforces the existing
   static identity model (`config/identity.v1.toml` via
   `crates/identity`): the supplied `--approver` must be a declared
   principal holding a role granted the `approve` action, exactly as
   `approve prd` and `approve plan` enforce it today. An undeclared
   principal fails closed with the existing identity-denial path
   (`principal_not_declared`). No new authorization mechanism; no
   acceptance of arbitrary `--approver` strings.
2. **Live acceptance sample and publish repo.** Integration tests use
   the SALSA-3-35 decomposition fixture corpus against a temporary
   local publish repository created by the test (the existing
   ADR-0010 local-publication path resolved through
   `MAMBO_LOCAL_PUBLISH_REPO`); tests must not depend on live
   database state. The *live* operator check after merge is the
   parked MAMBO-E-01 program: request
   `01a2534a-e646-720e-80e1-3d9183d8561e`, decomposition run
   `01a2534a-e646-720e-80e1-3d9183d8561e--decomposition-1`, converged
   `decomposition-tree.v1` manifest digest
   `sha256:9d1cdb4201dec67f7ca1ed526ceeb9888631f9701e8fdaa7e448cff3dc86bf8c`
   (terminal tickets envelope at evidence seq 432). Operator
   validation of that live program is not part of this ticket's
   committed test suite.
3. **Command surface.** The binary is `mambo` (MAMBO-7-03 cutover).
   Implement `mambo approve dag` and `mambo program show`. Do not
   introduce or retain any `salsa` command surface; occurrences of
   `salsa` elsewhere in this ticket read as `mambo`.
4. **Retry and rejection semantics.** Mirror Gate P's bounded-rework
   convention: a machine-half (happy gate) failure re-enters the
   decomposition stage exactly once with the violation set as revise
   context, then escalates on a second machine-half failure. A first
   human rejection (with note) re-enters decomposition exactly once
   with the note in stage input; a successfully revised DAG returns
   for a fresh digest-bound Gate D approval (new reserve/consume);
   if that rejection-triggered rerun fails to converge or fails the
   machine half, escalate immediately; a second human rejection
   escalates.

## 1. Why — one human judgment for a whole program

Per-ticket human approval does not scale past toy programs, and
machine-only ratification of generated work violates the risk-tier
posture while the decomposition stages are unproven. ADR-0012 places
one concentrated human judgment here: the operator ratifies the entire
ticket DAG once, after a machine half has already proven every ticket
lint-conformant and the DAG structurally sound. That single approval
is also the authority grant that lets dispatch (SALSA-3-37) proceed
without per-ticket plan approvals for low-tier work.

## 2. Required change

1. **Machine half (happy gate).** On decomposition completion the
   program workflow re-validates the artifact tree independently of
   the stage's self-lint (defense in depth, evaluator independence):
   every ticket through the real linter, DAG structural checks
   (acyclic, edges resolve, risk tiers within the policy vocabulary,
   budget allocations sum within envelope, every P0 PRD requirement
   covered). Any failure fails closed back to the decomposition stage
   with the violation set as revise context; bounded retries, then
   escalate.
2. **Human half.** `salsa approve dag <program-id> --approver
   <principal>` over the pinned decomposition artifact digest
   (reserve/consume, digest-bound exactly like plan approvals).
   Presentation for review: `salsa program show <program-id>` renders
   the DAG (tickets, edges, tiers, allocations, P0 traceability) from
   the manifest. Rejection with a disposition note re-enters
   decomposition with the note in context.
3. **Dispatch-authority record.** Consuming the DAG approval narrates
   a `program-authority` evidence record enumerating the member
   tickets and their tiers. Per ADR-0012's autonomy bound, this
   authority auto-grants future per-ticket PLAN approvals for T0/T1
   members only; T2+ members still require fresh human plan approval
   at dispatch time. Merge autonomy is untouched (ADR-0011 governs).
4. **Ticket publication.** On ratification, ticket files are published
   from the artifact tree into `docs/tickets/<program-id>/` via the
   existing local publication path (ADR-0010 conventions), committed
   with factory authorship, evidence-linked to the program chain. The
   published bytes MUST equal the ratified artifact bytes (digest
   check at publish).

## 3. Acceptance criteria

1. [ ] Live: the SALSA-3-35 sample program passes the machine half, is
   ratified via `salsa approve dag`, and its tickets appear under
   `docs/tickets/<program-id>/` in a factory-authored commit whose
   file digests match the ratified artifact (asserted by an
   integration test against the local publish repo).
2. [ ] The machine half refuses a tampered artifact tree (one ticket
   mutated post-stage) — digest mismatch, fail closed (test).
3. [ ] The happy-gate checks catch each fixture class: lint-violating
   ticket, cyclic DAG, dangling edge, over-envelope allocation,
   uncovered P0 (table-driven tests, independent of the 3-35 stage
   self-lint implementation).
4. [ ] `program-authority` record: consuming the DAG approval writes the
   record enumerating members and tiers; a T0 member's later plan
   approval resolves from it without operator action, while a T2
   member's does not (workflow tests).
5. [ ] Rejection path: `salsa approve dag` rejection with a note re-enters
   decomposition exactly once with the note present in stage input,
   then escalates on second rejection (test).
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Dispatch of ratified tickets (SALSA-3-37).
- Rollup and feedback (SALSA-3-38).
- Any relaxation of merge policy or risk tiers; any T2+ approval
  automation.
- Delta-ratification of revised DAGs mid-program (SALSA-3-38 carries
  the feedback loop; delta Gate D ships there).

## 5. Permitted new dependencies

None. Linter, approvals, evidence, publication, and digest machinery
all exist.
