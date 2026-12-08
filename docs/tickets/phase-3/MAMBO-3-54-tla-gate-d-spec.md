# MAMBO-3-54: TLA+ model-checked specification of the Gate-D decomposition machine

- Status: PROPOSED (operator lane; pipeline frozen per 2026-12-08 ruling)
- Size: M
- Priority: P1
- Phase: C of the harness-first program (specs before code)
- Permitted new dependencies: none in the Rust workspace. The TLA+ tools
  (TLC model checker, Java runtime) are a host/CI tool installation only,
  mirroring the MAMBO-3-51 cargo-mutants posture — never a crate dependency.

## Context

The Gate-D machine half (MAMBO-3-46, landed 2026-12-08) is a pure state
machine: decomposition stage responses are applied in replay order, a
validation gate transforms the terminal envelope, failures may retry once,
and the terminal topology is constrained by the hand-written recipe in
ticket §0.10. That recipe is a manual state enumeration — and during
round 11 planning, the critique's one genuine catch was that a plan's
topology rule over-rejected a valid path (fail → retry-pass → Pending).
A model checker enumerates exactly this space mechanically.

This ticket writes the TLA+ specification of the machine and runs TLC
over it, making the topology an exhaustively checked artifact instead of
prose. It is also flagship collateral: "the gate was model-checked before
the code was trusted" is the enterprise story in one sentence.

## Scope

1. `specs/tla/GateD.tla` — a TLA+ spec of the Gate-D decomposition
   machine as implemented in `crates/orchestration/src/decomposition.rs`:
   stage-response application (`apply`), Gate-D validation outcome
   decoding (pass / fail with canonical defects / corrupt), the
   single-retry rule (retry state as a pure function of replayed response
   history — ticket §0.11 of MAMBO-3-46), and terminal states
   (Pending/AwaitingRatification/Escalated per the §0.10 topology table).
2. `specs/tla/GateD.cfg` — TLC configuration checking, at minimum:
   - Safety: no corrupted or noncanonical Gate-D outcome ever reaches
     AwaitingRatification; no more than one retry per failure; terminal
     topology exactly matches the §0.10 table (every allowed history
     reaches its specified terminal, every disallowed history is
     unreachable or rejected).
   - Liveness (under fairness): every run reaches a terminal state.
3. A refinement map document (`specs/tla/REFINEMENT.md`) tying each TLA+
   action to the Rust symbol it abstracts (file + function, verified
   against the landed code), so drift is auditable.
4. A `make tla` target (crates/Makefile or repo-root Makefile, wherever
   house convention puts it) that runs TLC headlessly and fails nonzero
   on any violation. CI wiring is OPTIONAL in this ticket; if the CI
   image lacks Java, document the local invocation and defer CI to a
   follow-up rather than bloating the image here.
5. The TLC run transcript (states generated, diameter, no errors) goes in
   `docs/reports/phase-3/MAMBO-3-54-verified-facts.md`.

## Non-goals

- No change to the Rust implementation. If TLC finds a genuine defect in
  the landed machine, STOP and escalate to the operator with the trace —
  that is a separate fix ticket, not scope creep here.
- No full deterministic-simulation testing of Restate orchestration
  (explicitly ruled out 2026-12-08).
- No TLA+ for other subsystems yet; Gate D is the flagship.

## Acceptance criteria

1. TLC completes with zero violations on the spec, checking all stated
   safety properties and the liveness property.
2. The §0.10 topology table is encoded as a checked property, not prose:
   deliberately mutating one table row in the spec and re-running TLC
   produces a violation (demonstrated in the report, then reverted).
3. The round-11 near-miss path (fail → retry-pass → Pending) is reachable
   in the model (positive check — the spec must not over-reject it).
4. REFINEMENT.md maps every action to an existing symbol in
   decomposition.rs with accurate references.
5. `make tla` (or documented equivalent) runs the whole check headlessly.

## Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green (the
workspace is untouched, but prove it). Plus the TLC run itself.

## Commit

Exactly one commit: `MAMBO-3-54: TLA+ model-checked spec of the Gate-D
decomposition machine`. No trailers.
