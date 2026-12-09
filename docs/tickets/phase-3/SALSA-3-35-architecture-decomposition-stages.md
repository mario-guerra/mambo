# SALSA-3-35 — Program layer: architecture and decomposition stages

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** L ·
**Status:** MERGED (`fcf4e65`) — second of the ADR-0012 chain.

**Depends on:** SALSA-3-34 (program envelope + PM stage — the ratified
PRD is this ticket's input).

**Spec basis:** ADR-0012 §Decision items 3–4; gap ledger row #53;
`.agent/workflows/architect.md` and `tickets.md` (the skills these
stages consume); `crates/contracts/src/ticket_lint.rs` (the frozen
TKT001…TKT011 rule table the decomposition output must satisfy).

## 1. Why — from ratified intent to machine-checkable work

A ratified PRD states what to build; nothing yet turns it into
dispatchable work. The solo-protocol already defines the two
transformations — PRD → architecture spec (`architect.md`) and spec →
dependency-explicit tickets (`tickets.md`) — and the factory already
owns the machine contract for the output: the ticket linter. This
ticket wires the two stages so the decomposition emits tickets the
linter provably accepts, closing the loop between generation and
enforcement (the gap #46 lesson at program scale).

## 2. Required change

1. **Architecture stage.** A planning-class durable stage consuming a
   versioned `architect` skill (derived from
   `.agent/workflows/architect.md`, hash-pinned). Input: epic + ratified
   PRD. Output: an architecture spec artifact in CAS (component
   boundaries, contracts, data flows, risks, explicit build order
   rationale), narrated on the program chain. Critique → revise loop
   applies. No standalone human gate (ADR-0012: defects surface at
   Gate D where consequences are visible as tickets).
2. **Decomposition stage.** A planning-class durable stage consuming a
   versioned `tickets` skill (derived from `.agent/workflows/tickets.md`,
   hash-pinned). Input: PRD + architecture spec. Output, stored in CAS
   as one artifact tree: (a) a set of ticket files each individually
   conformant to TKT001…TKT011; (b) a **DAG manifest**
   (`program-dag.v0` schema): ticket list, dependency edges, per-ticket
   risk tier, per-ticket budget allocation within the epic envelope,
   and a traceability map from every P0 PRD requirement to ≥1 ticket.
3. **Self-lint before emission.** The decomposition stage runs the
   ticket linter (library call into `contracts::ticket_lint`) and DAG
   structural validation (acyclic; edges resolve; allocations sum
   within envelope; P0 coverage total) over its own output INSIDE the
   stage loop, feeding violations back as revise context — bounded
   retries, then escalate. The stage never emits an artifact that the
   Gate D machine half would refuse.
4. **Ticket numbering and placement.** Generated tickets are assigned
   ids in a program-scoped namespace recorded in the manifest; files
   land in the program's artifact tree, not in `docs/tickets/`, until
   Gate D ratification (SALSA-3-36) publishes them.

## 3. Acceptance criteria

1. [ ] Against the SALSA-3-34 sample epic's ratified PRD, the two stages
   run end-to-end live: `salsa evidence <program-id>` shows
   architecture artifact, decomposition artifact, and critique records
   in order; the decomposition artifact contains ≥2 tickets and a
   valid `program-dag.v0` manifest.
2. [ ] Every emitted ticket passes `salsa ticket lint` byte-for-byte as
   emitted (integration test extracts the artifact tree and runs the
   real linter — zero violations).
3. [ ] DAG validation refuses fixtures with a cycle, a dangling edge, an
   over-envelope allocation sum, and an uncovered P0 requirement
   (table-driven unit tests).
4. [ ] A deliberately lint-hostile intermediate (fixture) is corrected
   through the self-lint revise loop within bounded retries, or
   escalates — both paths asserted in workflow tests.
5. [ ] Stage spend is attributed to the program id; both stages respect
   the epic envelope.
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Gate D ratification and publication of tickets into `docs/tickets/`
  (SALSA-3-36).
- Dispatch, rollup, feedback (SALSA-3-37/3-38).
- Modifying the frozen lint rule table or ticket template.
- New skills beyond versioned derivations of the two existing
  workflows.

## 5. Permitted new dependencies

None. Schema validation, CAS, critique loop, and the ticket linter are
existing crates; the DAG checks are plain graph code (std only).
