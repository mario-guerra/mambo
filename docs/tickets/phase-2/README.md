# Phase 2 tickets — rules of engagement

**Status: RATIFIED (operator, 2026-11-19).** Ticket files are authored in
dependency-graph waves; a ticket is dispatchable once its file exists, its
dependencies are merged, and (unless marked *direct*) its live planning
run has passed the plan gate per D4: critique GO auto-advances T0/T1,
human ratification required for T2+.
Binding inputs: `SCOPE.md` (ratified 2026-11-19; D4 2026-11-20) and
`docs/architecture/execution-loop-defect-resolutions.md` (ratified in
full 2026-11-19).

## Rules (binding for every ticket)

Phase 1 discipline carries over unchanged:

- Implement only the assigned ticket's acceptance criteria; out-of-scope
  items are forbidden even if trivially easy.
- `.lockedfiles` globs are never created, modified, or deleted. Schemas
  and ratified design documents are frozen; code conforms to them, never
  the reverse. Apparent conflicts: STOP, write the exact conflict to
  `docs/reports/phase-2/escalations.md`, end the run.
- New dependencies only if named in the ticket's "Permitted new
  dependencies" section.
- Done = `cargo fmt --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace` green from `crates/`, ajv suite
  green from `contracts/tests`, plus the ticket's Validation section.
- Exactly one commit, subject `SALSA-2-NN: <ticket title>`. No trailers.
  Never commit `research/` or `.tmp/`.
- Deliverable reports go in `docs/reports/phase-2/` — the only docs path
  a builder may write to.

**New in Phase 2 — factory-first dispatch under D4.** Every substantial
ticket is planned by the factory before dispatch: the ticket is submitted
as a planning request and the live pipeline produces a plan with chained
evidence. Per D4 (exception-based supervision), a critique GO auto-advances
the plan for T0/T1 requests — no per-plan human ratification; T2+ plans
require operator ratification; NO-GO or exhaustion escalates to the
operator. The builder receives the ticket plus the gated plan (referenced
by digest once the CAS exists; verbatim before then). Tickets marked
*(direct)* below are mechanical enough to be architect-planned.

**New in Phase 2 — escalation disposition.** Every escalation routes to
the operator — no architect triage shortcut (D4 amendment). The architect
prepares a plain-language disposition and recommendation before the
operator rules; unjudgeable residual risk defaults to reject.

**New in Phase 2 — ticket amendment protocol (E2-08).** Every normative
claim in a ticket amendment must be verified against its source (run the
cited tool, read the cited file) before the amendment lands — an unverified
claim in frozen inputs becomes a defect generator for every subsequent
planning pass. A ticket may carry at most one amendment layer: if a second
amendment would contradict or qualify an earlier one, the ticket is
rewritten clean instead, so planning always consumes one coherent document.

**New in Phase 2 — plan authority boundary (E2-09).** A plan resolves
ambiguity only *within* its ticket's scope. If satisfying the ticket
requires designing cross-cutting infrastructure — any mechanism, service,
table, convention, or protocol that other tickets would reuse or be bound
by — the plan does not design it: the run escalates the gap to the
architect, who decides it at the architecture level (ADR or ticket
amendment) before planning resumes. A ratification brief must list every
judgment call a plan made; a cross-cutting invention appearing there is
grounds for rejection regardless of design quality. (Origin: the first
ratified SALSA-2-03 plan invented the factory's migration mechanism to
repair a false ticket premise; rejected at ratification, decided properly
as ADR-0009.)

## Ticket set (ratified 2026-11-19; 2-12 amended per D4 2026-11-20)

Order respects the dependency graph; contracts land before the code that
conforms to them.

| # | Title | Resolves | Depends on |
|---|---|---|---|
| SALSA-2-01 | Evidence envelope v1 schema + invariant tests | defect 7 | — |
| SALSA-2-02 | Execution stage contracts (code, review, fix, test) | D3 scope | 01 |
| SALSA-2-03 | CAS schema + artifact service | defects 1, 5, 8 (infra) | — |
| SALSA-2-04 | Planning workflow writes to CAS + retroactive import sweep | defect 1 | 03 |
| SALSA-2-05 | Approval state machine (reserve/consume/revoke, atomic CAS-row) | defects 2, 3 | 01 |
| SALSA-2-06 | Identity config + enforcement + checker grants *(gap-ledger entry)* | defect 6 | 05 |
| SALSA-2-07 | Routing v2: per-route `reasoning_effort`, Phase 2 budget defaults *(direct)* | D1, seed 2.4 | — |
| SALSA-2-08 | Three-way digest binding check (gate = approval = consumption) | defect 8 | 03, 05 |
| SALSA-2-09 | Plane A sandbox: pinned image, egress proxy, workspace lifecycle | D2 | — |
| SALSA-2-10 | Stage runner execution mode: agent-in-workspace, git-bundle export | defect 5 | 02, 03, 09 |
| SALSA-2-11 | Execution workflow: code → review → fix → test, digest-after-verify | defect 4, mission | 02, 08, 10 |
| SALSA-2-12 | Operator dispatch: intake initiates Restate, happy-gate exhaustion envelope, intake + planning-endpoint as persistent compose services, `salsa plan <ticket-file>` verb *(direct)* | seed 2.1, 2.3, D4 | 01 |
| SALSA-2-13 | GitHub App identity, draft PR, evidence envelope as PR comment | mission, ADR-0004 | 06, 11 |
| SALSA-2-14 | Escalation disposition as first-class artifact (`salsa` CLI + evidence) | seed 3 | 01, 05 |
| SALSA-2-15 | Phase 2 exit dogfood: the factory builds one of its own tickets | exit criterion | all |
| SALSA-2-16 | Scoped context snapshot: two-tier repo map (`repomap.v2`) *(direct)* | context governance; seqs 34–35 fail-closed | — |
| SALSA-2-17 | Planning envelope: emit budget-overshoot exception *(direct)* | evidence-loss defect, 2026-11-20 run | — |

Parallelizable fronts after 01/03 land: {04, 05, 07, 09, 12} are mutually
independent. The critical path is 01 → 02 → 10 → 11 → 13 → 15.

## Exit (restated from SCOPE.md)

SALSA-2-15 must produce: a live planning run, a ratified plan, a sandboxed
coding agent producing a patch, adversarial review with at least one fix
cycle, tests green, and a draft PR opened by the factory's GitHub App
identity with the evidence envelope rendered as a PR comment — the full
chain verifiable by `salsa verify-chain` and the request traceable by
`salsa evidence <id> --verify`.
