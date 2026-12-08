# MAMBO-3-55: Harness-spec-first planning — the architect ships the tests before the builder ships the code

- Status: PROPOSED (operator lane; pipeline frozen per 2026-12-08 ruling)
- Size: L
- Priority: P1
- Phase: C of the harness-first program (specs before code)
- Depends on: MAMBO-3-49 (the verify stage that will run the spec)
- Permitted new dependencies: none. Property testing uses `proptest`
  ONLY if it is already a workspace dependency; otherwise plain
  deterministic Rust tests — check first, do not add it.

## Context

Review findings across MAMBO-3-46's eleven rounds showed the builder's
degrees of freedom are the problem: ~70% of blocking findings were
mechanically checkable gaps the builder should never have been free to
create. The Datadog harness-first thesis (operator-endorsed 2026-12-08):
engineers own specs, agents own implementation. Today the planning plane
emits a plan document; the executable contract arrives only when the
builder writes its own tests — grading its own homework.

This ticket makes an executable harness spec a first-class PLANNING
deliverable: the planning plane (or the operator, for lane work) emits
failing tests and invariant assertions BEFORE the code stage runs, and
the code stage's job collapses to "make the shipped spec pass without
modifying it."

## Scope

1. A `harness-spec` planning artifact kind: one or more test files
   targeting the ticket's deliverable paths, shipped at plan approval,
   content-addressed like every other artifact.
2. Code-stage input materialization: the spec files land in the take's
   workspace (via the existing `.mambo-stage-input` mechanism from
   stage-runner) AND are copied into the test tree where cargo discovers
   them, before the builder's first turn.
3. Enforcement in the verify stage (MAMBO-3-49 machinery): the shipped
   spec files are hash-pinned; any modification, deletion, `#[ignore]`,
   or cfg-exclusion of a shipped spec test is a verify failure — the
   same tamper posture MAMBO-3-50 applies to pre-existing tests.
4. Prompt framing for the code stage: the spec is the contract; the
   builder may ADD tests but never alter shipped ones; a failing shipped
   test is fixed in production code only.
5. Ticket schema addition (docs convention only, no frozen-schema
   change): a `Harness spec:` section naming the shipped spec files, so
   lint can verify presence for tickets that declare one. Tickets
   without the section behave exactly as today (opt-in rollout).

## Non-goals

- No requirement that every ticket carries a spec (opt-in until the
  pipeline unfreezes and the practice proves out).
- No property-testing framework adoption beyond what the workspace
  already has.
- No planning-plane prompt rework beyond emitting the artifact (the
  architect-side authoring guidance is a skill/prompt change, allowed,
  but keep it minimal).

## Acceptance criteria

1. A ticket declaring `Harness spec:` with shipped spec files produces a
   code-stage workspace containing those files verbatim (digest-checked)
   in a location cargo test discovers.
2. Verify fails if a shipped spec file's content hash changes, if a
   shipped test is removed/renamed/ignored, or if the file is deleted;
   the failure names the file and the rule.
3. A ticket without the section runs exactly as today (regression test).
4. The code-stage prompt contains the contract framing when and only
   when a spec is shipped.
5. End-to-end demonstration on a toy ticket in the test suite: shipped
   failing test → builder-equivalent fixture makes it pass → verify
   green; fixture that edits the spec file → verify failure.

## Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green.

## Commit

Exactly one commit: `MAMBO-3-55: harness-spec planning artifacts with
tamper-proof code-stage enforcement`. No trailers.
