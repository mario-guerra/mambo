# Phase 1 Sprint Tickets — The Planning Loop

Decomposition of Phase 1 (reference architecture §10; README build phases)
into bounded, self-contained work orders for code-writing models. The models
execute **tickets, not ADRs**: every ticket pins its spec references, names
its permitted dependencies, and draws an explicit out-of-scope line. If a
ticket and an ADR appear to conflict, **stop and escalate** — do not
interpret.

## Rules of engagement (every ticket inherits these)

1. **Locked files.** Never create, modify, or delete anything matching a
   `.lockedfiles` glob (schemas, ADRs, policies, `contracts/tests/*`,
   workflows, critique records). If a ticket seems to require a contract
   change, the ticket is wrong: STOP, report the exact conflict, and wait.
   Code conforms to schemas — never the reverse. **The ticket files
   themselves (`docs/tickets/phase-1/*`) are T3-locked**: a model may not
   edit its own work order. Ticket deliverable reports go in
   `docs/reports/phase-1/` (writable).
2. **No scope invention.** Implement exactly what the ticket's acceptance
   criteria require. "While I was in there" changes are defects. Anything
   under **Out of scope** is forbidden even if trivially easy.
3. **Dependency allowlist.** Each ticket names its permitted new crates.
   Adding any dependency not on the list (including transitive feature
   flags that pull in networking, allocators, or macros doing codegen)
   requires escalation, not judgment.
4. **Definition of Done, uniform:** `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`
   green, plus the ticket's own validation section. No `unsafe` unless the
   ticket says so (none in Phase 1 do).
5. **One commit per ticket**, subject `SF-1-NN: <ticket title>`. No
   co-author trailers. Do not commit anything in `research/` or `.tmp/`.
6. **Evidence-first.** Every component that records anything records it in
   the shapes defined by `contracts/schemas/*` at their current version.
   Constants (stage names, enums, port ranges) are read from the schemas
   or mirrored with a conformance test — never retyped as free literals.

## Sprint plan

| Sprint | Theme | Tickets |
|---|---|---|
| 1 | Foundation & de-risking | SF-1-01 workspace, SF-1-02 Restate spike, SF-1-03 contracts crate, SF-1-04 dev stack |
| 2 | Evidence spine | SF-1-05 evidence store, SF-1-06 verify-chain, SF-1-07 no-UPDATE/DELETE test, SF-1-08 tracing, SF-1-09 evidence CLI |
| 3 | Gateway, intake, policy | SF-1-10 gateway core, SF-1-11 budget enforcement, SF-1-12 intake API, SF-1-13 policy records |
| 4 | The planning loop | SF-1-14 stage runner, SF-1-15 context-snapshot, SF-1-16 stage contracts, SF-1-17 planning workflow, SF-1-18 consistency tests, SF-1-19 P1 exit |

## Dependency graph

```mermaid
graph TD
  T01[SF-1-01 workspace] --> T02[SF-1-02 Restate spike]
  T01 --> T03[SF-1-03 contracts crate]
  T01 --> T04[SF-1-04 dev stack]
  T03 --> T05[SF-1-05 evidence store]
  T04 --> T05
  T05 --> T06[SF-1-06 verify-chain]
  T05 --> T07[SF-1-07 no-UPDATE/DELETE test]
  T04 --> T08[SF-1-08 tracing]
  T05 --> T08
  T05 --> T09[SF-1-09 evidence CLI]
  T03 --> T10[SF-1-10 gateway core]
  T04 --> T10
  T10 --> T11[SF-1-11 budget enforcement]
  T03 --> T12[SF-1-12 intake API]
  T05 --> T12
  T13 --> T12
  T03 --> T13[SF-1-13 policy records]
  T03 --> T14[SF-1-14 stage runner]
  T10 --> T14
  T11 --> T14
  T14 --> T15[SF-1-15 context-snapshot]
  T03 --> T16[SF-1-16 stage contracts]
  T02 --> T17[SF-1-17 planning workflow]
  T12 --> T17
  T13 --> T17
  T14 --> T17
  T15 --> T17
  T16 --> T17
  T05 --> T18[SF-1-18 consistency tests]
  T08 --> T18
  T14 --> T18
  T17 --> T18
  T18 --> T19[SF-1-19 P1 exit]
  T06 --> T19
  T07 --> T19
  T08 --> T19
  T09 --> T19
```

## P1 exit (what Phase 1 must prove)

The factory plans one of its own Phase 2 features end-to-end with evidence
(ref-arch §10). The exit is gated by the verification-bill items for P1:
`verify-chain` + daily timer (SF-1-06), no-UPDATE/DELETE test (SF-1-07),
contract↔evidence consistency test and evidence↔span↔attribution + span-id
tests (SF-1-08/18). SF-1-19 is the checklist that asserts all of it.

Phase 1 is **read-only, zero blast radius**: no GitHub mutations, no plane-B
execution, no auto-merge, no ratchet promotion. Anything touching those is
Phase 2+ and out of scope for every ticket here.
