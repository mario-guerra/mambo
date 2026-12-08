# MAMBO-3-56: Runner passes the pinned model identity to the harness at launch

- Status: PROPOSED (operator lane; pipeline frozen per 2026-12-08 ruling)
- Size: S
- Priority: P1 (cheap, closes the residual crash class from gap #103)
- Depends on: MAMBO-3-53 (landed; established that the gateway enforces
  the pin and evidences mismatches)
- Permitted new dependencies: none

## Context

The gap #103 root cause (see ledger addendum, 2026-12-08): the stage
runner launches the vendor harness with no model flag and no env hint,
so the harness assumes its built-in default model. The gateway enforces
the pinned route model on every provider-bound request regardless — but
the harness's BELIEF still drives client-side behavior: context-window
budgeting, compaction dialect (which emitted the `system`-role message
the frozen wire profile correctly rejected, burning a $15.51 take), and
self-accounted usage numbers in transcripts at the wrong list prices.

MAMBO-3-53 made mismatches visible. This ticket removes the mismatch at
its origin: tell the harness what model it is actually on.

## Scope

1. The stage runner's harness launch path (`claude_exec_argv` and the
   facade environment builder in `crates/stage-runner/src/adapters.rs`)
   passes the pinned model identity for the stage's route — via the
   harness's model flag and/or environment variable, whichever the
   harness honors for the anthropic-messages surface.
2. The runner learns the pinned identity from configuration/dispatch
   plumbing, NOT by hardcoding: no routing model identifier may appear
   in source, tests, or docs outside config/, reports/, or fixtures/
   (the model-leak guard scans all .md/.rs/.toml files). Thread the
   value from wherever the route is already resolved.
3. Equivalent treatment for the OpenAI-surface harness launch if it has
   the same defaulting behavior (verify; if it already receives its
   model, document that in the report and leave it alone).
4. The gateway's `ModelPinMismatch` evidence (MAMBO-3-53) remains the
   backstop and should now fire approximately never: assert in a test
   that a correctly launched harness session produces no mismatch event.

## Non-goals

- No change to gateway enforcement or attribution (done in 3-53).
- No attempt to fix the vendor harness's internal fallback logic; we
  only remove the reason it guesses.

## Acceptance criteria

1. Unit test: the composed harness argv/env for an anthropic-pinned
   stage carries the route's model identity (config-loaded in the test,
   never a literal identifier).
2. Unit test: a launch with the identity supplied produces zero
   `ModelPinMismatch` events through the facade path.
3. The model-leak guard stays green (no identifiers outside permitted
   paths).
4. Existing stage-runner tests pass unmodified.

## Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green.

## Commit

Exactly one commit: `MAMBO-3-56: pass pinned model identity to the
harness at launch`. No trailers.
