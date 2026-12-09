# MAMBO-3-65 — Durable terminal evidence for mixed-history Gate D retries

**Sprint:** 3 · **Priority:** P2 · **Effort:** M ·
**Status:** MERGED (`57aa24c`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** MAMBO-3-54 (whose model checking surfaced the corners
and whose spec/config/refinement map must be updated in lockstep);
MAMBO-3-46 (the landed machine half being extended).

**Spec basis:** MAMBO-3-54 verified-facts report §8 (fail-closed
corners); ADR-0012 §Decision item 5 (Gate D semantics — evidence-linked
terminals). The MAMBO-3-46 §0.10 table is immutable recorded history;
this ticket's §2.1 table supersedes it going forward, exactly as a new
ticket may.

---

## 1. Why — the machine refuses its own terminal and leaves no evidence

The MAMBO-3-54 model check surfaced two reachable histories where the
Gate D machine produces a terminal its own `finish()` validator then
refuses (`validate_terminal_decomposition_envelope`, mixed-history
rejection at `crates/orchestration/src/decomposition.rs:1757-1766` at
base `ab9c77c`):

1. Gate D failure, then a **self-lint-exhausted** retry — history
   `⟨fail, exhausted⟩`; the machine computes
   `Escalated("decomposition-lint")`.
2. Gate D failure, then a **transport-failed** retry — history
   `⟨fail, failed⟩`; the machine computes `Abandoned`.

In both, the workflow errors out instead of durably recording the
terminal envelope: nothing invalid is ever accepted (fail-closed), but
the evidence chain carries no terminal record of what happened — an
audit-log blind spot inconsistent with the evidence discipline
everywhere else.

## 2. Required change

1. **Terminal-topology extension.** The terminal validator accepts the
   two mixed histories with exactly the terminals the machine already
   computes — the superseding topology rows being:

   | Tickets history | Terminal |
   |---|---|
   | `⟨fail, exhausted⟩` | `Escalated("decomposition-lint")` |
   | `⟨fail, failed⟩` | `Abandoned` |

   All other rows of the landed topology are unchanged. No new
   terminal kinds, gates, or retry semantics.
2. **Durable envelope.** Both histories produce a durably recorded
   terminal envelope on the program chain, identical in shape to the
   existing terminals' evidence.
3. **Spec lockstep.** `specs/tla/GateD.tla` /
   `specs/tla/GateD.cfg` updated so `MachineTerminalTable` includes
   the two rows and `accepted` is TRUE for them; `make tla` green;
   `specs/tla/REFINEMENT.md` line references refreshed for every
   symbol this ticket moves. The TLC transcript (state count delta
   explained) goes in
   `docs/reports/phase-3/MAMBO-3-65-verified-facts.md`.

## 3. Acceptance criteria

1. [ ] Workflow tests drive both histories end-to-end: each run
   terminates with the table's terminal durably recorded on the chain
   (no workflow error), asserted at the evidence level.
2. [ ] Every pre-existing topology row still terminates exactly as
   before (the existing decomposition workflow tests pass unmodified,
   except any that asserted the old refusal behavior for these two
   histories — those are updated to assert the durable terminal, with
   the change called out in the commit body).
3. [ ] A genuinely invalid mixed history (e.g. `⟨exhausted, pass⟩`)
   is still refused fail-closed (test).
4. [ ] `make tla` green with the extended table; mutating one of the
   two new rows fails TLC (spot-check, reverted byte-identically);
   transcript in the report.
5. [ ] Full DoD green.

## 4. Out of scope

- New retry semantics, terminal kinds, or escalation gates.
- Changes to `GateD_round11.cfg` or the round-11 positive check.
- Restate transport/crash-resume modeling.
- Any frozen schema or ADR edit — if the terminal-envelope schema
  cannot express the two terminals (it already expresses both kinds),
  STOP and escalate.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green,
plus `cargo test -p orchestration -- --ignored` (credentialed tier,
env per `crates/README.md`) and `make tla`.

## 7. Commit

Exactly one commit: `MAMBO-3-65: durable terminal evidence for
mixed-history Gate D retries`. No trailers.
