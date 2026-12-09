# SALSA-4-01 — Ticket lint accepts the MAMBO prefix (B9)

**Sprint:** 4 · **Priority:** P1 · **Effort:** S · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete)

**Depends on:** none — first ticket in the phase. Touches
`crates/contracts/src/ticket_lint.rs` (rule, remedy strings,
fixtures), `docs/operations/ticket-template.md`.

**Spec basis:** `docs/mambo-rebrand-plan.md` §B9 and §"Suggested
ticket sequencing" item 1; the ticket-lint contract (SALSA-3-10) and
its intake enforcement (SALSA-3-11); plan ground rule 2 (immutable
history — existing ticket IDs are never renumbered or retitled).

## 1. Why

`crates/contracts/src/ticket_lint.rs` rule TKT001 enforces the literal
title grammar `# SALSA-<N>-<NN> — <title>`. Intake consumes the lint
fail-closed (SALSA-3-11): until this ticket lands, no `MAMBO-N-NN`
ticket can enter the factory at all. This is the deliberate first
surface of Phase B — it unblocks authoring future MAMBO-prefixed
tickets while changing nothing the running pipeline depends on.
In-flight and historical tickets keep their SALSA IDs forever
(SALSA-3-27 is mid-execution; SALSA-3-28/29/30 are queued), so the
lint must accept **both** prefixes, not swap one for the other.

## 2. Required change

1. Extend TKT001 in `crates/contracts/src/ticket_lint.rs` so the
   title heading accepts `# MAMBO-<N>-<NN> — <title>` in addition to
   `# SALSA-<N>-<NN> — <title>`. Everything else about the grammar
   (numeric phase and ticket numbers joined by `-`, spaced em dash,
   non-empty title) is unchanged. Any other prefix remains a
   violation.
2. Update the rule's `requirement` and `remedy` strings to name both
   accepted prefixes, and extend the lint's fixtures/unit tests to
   cover: a valid `MAMBO-` title, a valid `SALSA-` title, and a
   rejected third prefix.
3. Update `docs/operations/ticket-template.md` in the same ticket:
   the TKT001 sentence in §2 and the skeleton/invocation examples
   document the dual-prefix grammar, with a note that existing SALSA
   IDs are immutable and new tickets use the MAMBO prefix.
4. No change to intake (SALSA-3-11 calls the shared
   `contracts::ticket_lint::lint_ticket` seam in-process and inherits
   the new grammar automatically) and no change to any existing
   ticket file.

**Blast radius:** MEDIUM — the lint is consumed at intake
fail-closed; a grammar bug refuses all new work (at $0.00, which is
at least cheap). **Rollback:** revert the commit; the lint is pure
text-in/diagnostics-out with no stored state, so rollback restores
the SALSA-only grammar with no migration.

## 3. Acceptance criteria

1. [ ] A fixture ticket titled `# MAMBO-5-01 — <title>` passes the
   lint; an otherwise-identical fixture with a third prefix (e.g.
   `# FAB-5-01 — …`) is rejected under TKT001.
2. [ ] Every existing ticket file under `docs/tickets/` that passed
   the lint before this change still passes (no regression for the
   SALSA prefix).
3. [ ] TKT001's requirement and remedy strings name both prefixes;
   diagnostics remain one actionable line per violation in the
   canonical format.
4. [ ] `docs/operations/ticket-template.md` documents the dual-prefix
   grammar and the SALSA-ID immutability rule.
5. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Renaming, renumbering, or retitling any existing ticket file or ID
  (forbidden by plan ground rule 2).
- Removing acceptance of the `SALSA-` prefix, now or later — history
  stays valid input forever.
- Any other lint rule change (TKT002–TKT011 untouched).
- Intake, CLI, or any surface outside the lint and the template doc.

## 5. Permitted new dependencies

None.
