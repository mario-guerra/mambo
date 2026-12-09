# MAMBO-3-61 — Stateright model: implementation-level check of the Gate D machine

**Sprint:** 3 · **Priority:** P1 · **Effort:** M ·
**Status:** MERGED (`74a2fc8`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** MAMBO-3-54 (the TLA+ spec whose invariants this model
mirrors at implementation level; its `GateD.cfg` property list and
state count are this ticket's parity targets).

**Spec basis:** ADR-0012 §Decision item 5 (Gate D semantics);
MAMBO-3-46 §0.10 terminal-topology table (frozen recorded history);
operator direction (mario-guerra, 2026-12-08): layered verification —
design-level TLA+ plus implementation-level model checking of the real
code, same invariants at both layers.

---

## 1. Why — the refinement map is prose, and prose drifts

MAMBO-3-54 model-checked the *design* of the Gate D decomposition
machine, but its connection to the Rust implementation is
`specs/tla/REFINEMENT.md` — a hand-maintained map of line references
that nothing mechanically enforces. If `decomposition.rs` changes
behavior, TLC keeps passing over the old abstraction and the map rots
silently.

Stateright (crates.io, MIT, ~7 years mature, the implementation-level
model checker in Datadog's harness-engineering stack) closes that gap:
it is an embedded model checker — the model is Rust code in this
workspace, so it can drive the **production**
`DecompositionMachine` directly. Every reachable sequence of stage
responses is explored against the same invariants `GateD.cfg` checks,
inside `cargo test`. A behavioral change in the machine fails the
workspace test suite immediately: no Java, no host tool, no refinement
map on the trust path.

## 2. Required change

1. **Dev-dependency.** Add `stateright` (pinned exact version) to
   `crates/orchestration` under `[dev-dependencies]` only. Shipped
   binaries are unchanged; the checker exists solely at test time.
2. **The model.** A test-side `stateright::Model` implementation whose
   state IS the production `DecompositionMachine` (constructed through
   its public constructor, advanced only through its public
   `apply`/`apply_response`/`finish` API — no reimplementation of
   transition logic, no test-only shadow machine). Actions enumerate
   the stage-response alphabet the TLA+ spec models: completed
   non-Tickets stages, critique GO/HOLD, Tickets pass / well-formed
   fail / self-lint-exhausted / malformed (rejected), transport-failed
   stages, and `finish`.
3. **Properties, with provenance.** Every invariant in `GateD.cfg`
   gets its Stateright analog, each annotated with a comment naming
   the TLA+ property and the ADR-0012/§0.10 row it mirrors: TypeOK
   (shape), PendingOnlyFromWellFormedPass, RejectedRunsYieldNoOutcome,
   SingleRetry, EscalationRequiresCompletedRetry, MachineTerminalTable,
   TopologyTableChecked, and termination (modeled as "every maximal
   path reaches a terminal or rejected state" under the bounded action
   alphabet).
4. **Cross-layer parity check.** The test asserts the explored
   distinct-state count against the TLC-reported count for the same
   abstraction (80 at `GateD.cfg`'s bounds, from the MAMBO-3-54
   verified-facts report), with a comment explaining any principled
   difference (e.g. payload folding). A divergence is a failure: it
   means the two layers no longer model the same machine.
5. **Runtime budget.** The exploration runs in the default
   `cargo test --workspace` tier (no `#[ignore]`), completing in
   single-digit seconds (the space is ~10² states; document the
   measured time in the test's comment).
6. **REFINEMENT.md note.** Add a short section recording that the
   Stateright model supersedes the prose map as the *enforced* link,
   while the map remains the TLA+-to-Rust reading guide.

## 3. Acceptance criteria

1. [ ] The model drives the production `DecompositionMachine` via its
   public API exclusively — grep-auditable: the test module contains
   no transition `match` over stage names, only calls into the
   production type.
2. [ ] All `GateD.cfg` invariant analogs pass; temporarily mutating
   one expected terminal in the property table (spot-check, reverted
   byte-identically) makes the checker fail with a counterexample
   trace, and the transcript of both runs goes in
   `docs/reports/phase-3/MAMBO-3-61-verified-facts.md`.
3. [ ] The round-11 path (Tickets fail → retry pass → Pending) is
   asserted reachable with its witness path recorded — the same
   positive check `GateD_round11.cfg` performs at design level.
4. [ ] The distinct-state parity assertion against the TLC count
   passes, with any abstraction difference explained in a comment.
5. [ ] The exploration runs un-ignored inside `cargo test --workspace`
   and the full DoD is green.
6. [ ] Every property carries its TLA+/ADR provenance comment.

## 4. Out of scope

- Any change to production code in `crates/orchestration/src/` —
  if the model finds a genuine defect, STOP and escalate with the
  counterexample trace; the fix is a separate ticket.
- Modeling Restate transport, journaling, or crash-resume (the ruled
  out deterministic-simulation scope, 2026-12-08). The model covers
  the pure machine exactly as the TLA+ spec does.
- Stateright's actor runtime, network models, or UI explorer — only
  the embedded checker over a sequential state machine.
- Replacing or demoting the TLA+ spec; both layers are kept
  deliberately.

## 5. Permitted new dependencies

`stateright` (exact pinned version) as a `[dev-dependencies]` entry of
`crates/orchestration` only. Nothing in `[dependencies]` anywhere;
shipped binary closure unchanged (auditable via `cargo tree -e normal`).

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green,
including the new exploration. `cargo tree -e normal -p orchestration`
shows no `stateright` in the normal dependency graph.

## 7. Commit

Exactly one commit: `MAMBO-3-61: Stateright implementation-level model
check of the Gate D machine`. No trailers.
