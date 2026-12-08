# MAMBO-3-58: Skeleton-first code stage (exploratory)

- Status: PROPOSED (operator lane; pipeline frozen per 2026-12-08 ruling)
- Size: M
- Priority: P2 (exploratory — validate on one real ticket before
  generalizing)
- Depends on: MAMBO-3-55 (harness-spec planning artifacts; a skeleton is
  the same artifact kind with a different payload)
- Permitted new dependencies: none

## Context

The most expensive builder failures are architectural: the model invents
a structure the plan didn't call for, and review catches it three stages
later. The harness-spec (MAMBO-3-55) constrains observable behavior;
this ticket constrains shape. The planning plane (or operator) ships a
COMPILING skeleton — module layout, type definitions, function
signatures with `todo!()` bodies, trait impls stubbed — and the code
stage fills in bodies. Architectural drift becomes mechanically
detectable: the skeleton's public surface is hash-pinned the same way
shipped spec tests are.

## Scope

1. Reuse the MAMBO-3-55 artifact kind and materialization path: a
   `skeleton` planning artifact whose files land in the deliverable
   paths (not the test tree) before the builder's first turn.
2. Enforcement in verify: the skeleton's public API surface (pub item
   names + signatures, extracted by a deterministic text pass — no
   type analysis) must survive into the candidate; removals or signature
   changes are verify failures unless the ticket carries an
   `Authorized skeleton changes:` section naming them (mirror of the
   MAMBO-3-50 authorized-test-removals pattern).
3. Builders may add private items freely; the constraint binds only the
   shipped public surface.
4. Prompt framing: the skeleton is the architecture; fill bodies, add
   private helpers, never redesign.
5. Pilot evidence: apply to one real S/M ticket end-to-end in the test
   suite (toy fixture acceptable, same posture as MAMBO-3-55 AC5).

## Non-goals

- No mandatory adoption; opt-in per ticket via the artifact's presence.
- No semantic signature comparison (textual normalization only).
- No generalization to non-Rust tiers in this ticket.

## Acceptance criteria

1. A ticket shipping a skeleton produces a code-stage workspace where
   the skeleton files are present verbatim at builder start
   (digest-checked).
2. Verify fails when a pub item from the skeleton is missing or its
   signature line changed without authorization; passes when only
   bodies and private items changed (tests for all three).
3. `Authorized skeleton changes:` entries suppress exactly the named
   failures.
4. Tickets without a skeleton behave exactly as today.

## Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green.

## Commit

Exactly one commit: `MAMBO-3-58: skeleton-first code stage with
pinned public surface`. No trailers.
