# ADR-0012: Program layer — governed path from epic to sequenced, evidenced work

**Status:** Accepted (operator-ratified 2026-12-02; authored the same
day under SCOPE.md Amendment A5's T3 authorization — the ADR-0011/A4
precedent) · **Date:** 2026-12-02 · **Owner:** Mario Guerra
**Corpus traceability:** operator rulings 2026-12-02 ("It needs to be
part of the launch feature set, or MAMBO is just an interesting toy
that is not truly useful for software development"; "there ought to be
a PM stage in there, going straight to the architect risks building
something that is not product-oriented. There is a pm workflow that
can be leveraged"); enterprise gap ledger #53; `.agent/workflows/pm.md`,
`architect.md`, `tickets.md` (the solo-protocol chain this layer
machine-encodes); ADR-0003 (versioned skills), ADR-0011 (merge-policy
engine); SALSA-3-24 (plan execution closure — the member-level
precedent for everything here).

## Context

MAMBO is ticket-granular. The machine plans, executes, gates, merges,
and evidences ONE pre-authored ticket at a time; everything above that
— product definition, architectural decomposition, the ticket DAG,
dependency-aware sequencing, and program-level rollup — lives in the
human architect loop. Asked to "build a system with a backend and a
frontend," the factory has no front door: the operator hand-decomposes
the epic and hand-sequences the dispatches.

The irony is that the missing capability already exists as governed
process — for humans. The solo-protocol workflows in `.agent/` define
the exact chain: `pm.md` (epic → PRD with personas, journeys, and
P0/P1/P2 requirements carrying binary acceptance criteria),
`architect.md` (PRD → architecture spec), `tickets.md` (spec →
dependency-explicit ticket set). And the factory already owns every
primitive the chain needs: durable workflows, critique/revise loops,
the happy gate, hash-chained evidence, CAS artifacts, approvals with
reserve/consume semantics, a ticket linter with a frozen rule table
(`crates/contracts/src/ticket_lint.rs`), budget attribution, and
plan-execution closure (SALSA-3-24) at the member level.

The operator has ruled this launch-blocking, and ruled that the chain
must begin with a PM stage: decomposition without product definition
yields systems that are architecture-shaped but not product-oriented.

## Decision

A **program layer** that machine-encodes the solo-protocol chain as a
durable, evidence-chained pipeline, composing existing primitives
rather than introducing new infrastructure. One new top-level request
type — the **program** — with this lifecycle:

1. **Epic intake.** `salsa program <epic.md>` submits an operator-
   authored epic brief (problem statement, goals, constraints, budget
   envelope) as a program request on its own evidence chain. The epic
   is the only required human-authored artifact.

2. **PM stage.** A planning-class stage consuming the `pm.md` skill
   (versioned per ADR-0003) transforms the epic into a PRD honoring
   the pm.md contract: executive summary, problem statement, personas,
   user journeys with friction points, and P0/P1/P2 feature
   requirements each carrying **binary** acceptance criteria. The PRD
   runs the existing critique → revise loop, is stored in CAS, and is
   narrated on the program chain. **Gate P (human):** the operator
   ratifies the PRD via the approvals system. This is the cheapest
   point in the entire pipeline to correct product misdirection — one
   document read versus N wrongly-aimed tickets — so it is the gate
   that stays human the longest.

3. **Architecture stage.** Consumes the ratified PRD and the
   `architect.md` skill; emits an architecture spec (component
   boundaries, contracts, risks) into CAS. Critique/revise applies. No
   standalone human gate: defects surface at Gate D, where the spec's
   consequences are visible as tickets.

4. **Decomposition stage.** Consumes PRD + spec and the `tickets.md`
   skill; emits a **ticket DAG**: a set of ticket files, each
   individually conformant to the frozen lint rules (TKT001…TKT011),
   plus a manifest declaring dependency edges, per-ticket risk tier,
   and per-ticket budget allocation within the epic's envelope.

5. **Gate D — DAG ratification.** Machine half: the happy gate runs
   the ticket linter over every emitted ticket, validates the DAG
   (acyclic, edges resolve, every P0 requirement traceable to ≥1
   ticket, budget allocations sum within envelope) — any failure fails
   closed back to decomposition. Human half: one operator approval
   ratifies the entire DAG. This single approval **grants dispatch
   authority** for the program's member tickets (bounded below).

6. **Dependency-aware dispatch.** A durable program workflow derives
   the **ready set** — tickets whose dependencies are all MERGED —
   from evidence, never from internal state, and dispatches ready
   tickets through the EXISTING per-ticket pipeline (`plan` →
   plan happy-gate → `execute` → gates → merge-policy engine).
   Dispatch is serial at launch (single-operator posture, matching the
   accepted concurrency limitation in the phase-3 dispatch boundary).
   Autonomy bound: Gate D's authority auto-grants per-ticket **plan
   approvals for T0/T1 tickets only**; T2+ tickets still require a
   fresh human plan approval, and merge autonomy remains governed
   solely by ADR-0011 — this ADR changes no merge policy.

7. **Escalation and feedback.** A member ticket's escalation parks
   that ticket (and transitively its dependents), never the siblings:
   independent subtrees keep flowing. After any disposition or merge,
   unstarted tickets may be revised through a decomposition-revision
   pass (re-ratified at a delta Gate D if scope changed). Lessons flow
   forward instead of being replayed N times.

8. **Program rollup.** `salsa status` (SALSA-3-33) gains a program
   view: the DAG with per-ticket state, cumulative attributed spend
   against the envelope, open escalations, and the critical path. A
   program completes when every non-CUT ticket is MERGED; a program
   exit note rolls up evidence references.

### What this deliberately is NOT

- Not a new orchestration substrate: programs are Restate workflows
  like everything else; stages are the existing stage-runner shape.
- Not a policy change: risk tiers, the merge-policy engine, budget
  ceilings, and the escalation contract are untouched.
- Not parallel dispatch, cross-program scheduling, or multi-tenant
  queueing — those are enterprise-scale concerns recorded in the gap
  ledger, not launch scope.
- Not autonomous epic authoring: the human owns intent; the machine
  owns everything between intent and merged code.

## Consequences

- The factory's unit of intake rises from ticket to epic, which is the
  difference between a harness and a factory (gap #53): "build me X"
  becomes a governed, evidenced, resumable pipeline run.
- Two human gates per program (PRD, DAG) replace N human gates per
  ticket for T0/T1 work — operator attention concentrates where
  judgment is highest-leverage, consistent with risk-tiers' "approval
  computed by policy" posture.
- The ticket linter becomes a load-bearing machine contract: the
  decomposition stage must emit what the linter accepts, closing the
  loop gap #46 opened (operator practice → machine enforcement).
- Evidence chains nest: ticket chains reference their program chain,
  so provenance runs unbroken from epic to merge commit.
- Failure modes are inherited, not invented: a parked member is the
  SALSA-3-24 closure semantics applied at one level up; the program
  workflow must therefore also inherit the retry boundary (a re-take
  of a member ticket is a fresh plan lineage, exactly as operated
  today).
- Carried by SALSA-3-34 (program envelope + epic intake + PM stage),
  SALSA-3-35 (architecture + decomposition stages), SALSA-3-36 (Gate D
  ratification), SALSA-3-37 (dependency-aware dispatch), SALSA-3-38
  (rollup + feedback) — all launch-blocking per Amendment A5.
