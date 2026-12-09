# MAMBO-3-51 — Verify stage: mutation testing scoped to deliverable paths

**Sprint:** 3 · **Priority:** P1 · **Effort:** M ·
**Status:** MERGED (`c06f9ce`) — third of the harness-first series (3-49 verify
stage, 3-50 test-integrity guards, 3-51 this).

**Depends on:** MAMBO-3-49 (runs as the final verify plane);
MAMBO-3-50 (ticket-lint section machinery this ticket's
`Mutation policy:` section reuses).

**Spec basis:** ADR-0013; the recurring mutation-vulnerable-test
finding class (three recorded occurrences: a test stays green when
the production wiring it claims to cover is deleted — most recently
MAMBO-3-46 round 9 finding F2); the harness-first position that
mutation testing is the deterministic backstop for assertion quality,
which no syntactic guard can check; cargo-mutants as the mature Rust
mutation tool.

---

## 1. Why — the only honest answer to "does this test test anything?"

The single most persistent review finding class in the factory's
history is the test that passes without its production code: invoke
the internal function directly, inject the state the production path
was supposed to produce, assert on shapes. MAMBO-3-50's guards catch
syntactic tampering, but they cannot judge whether a surviving test
*means* anything. Mutation testing can: delete or perturb the
production code and demand the suite notice. It converts the
factory's #1 judgment finding into a deterministic verdict, and it
does so only where it is affordable — scoped to the ticket's own
deliverable paths, never the whole workspace.

## 2. Required change

1. **Ticket section `Mutation policy:`** (optional; ticket lint
   learns its shape through the MAMBO-3-50 section machinery): names
   the scope — source paths or named functions within the ticket's
   deliverable paths — in which **zero surviving mutants** are
   accepted, plus an optional per-run wall-time bound with
   provenance. Absent section = mutation plane skipped (adoption is
   ratcheted ticket-by-ticket, not imposed retroactively; tightening
   to tier-based defaults is a later policy decision, not this
   ticket).
2. **Verify-plane integration**: when the section is present, verify
   runs `cargo mutants` (pinned version, installed on the execution
   plane image/host, not a crate dependency) restricted to the
   declared scope via its file/function filters, after the
   MAMBO-3-49/3-50 planes pass. Any surviving mutant inside the
   declared scope is a verify FAIL; the report enumerates each
   surviving mutant (file, line, mutation) machine-readably in
   `verify-report.v1`. Timeouts and unviable mutants are reported,
   never silently dropped.
3. **Budget honesty**: the mutation run respects the verify stage
   contract's wall-time budget; a scope whose mutation run exceeds it
   FAILs with a named `mutation-budget-exceeded` finding (the remedy
   is a narrower declared scope — a planning-time decision), never a
   partial silent pass.
4. **Registry/config**: the pinned cargo-mutants version and any
   profile-level defaults live beside the verification-profile
   registry entry (Rust profile only; the plane is profile-dispatched
   like every other verify plane).

## 3. Acceptance criteria

1. [ ] Fixture crate with a deliberately mutation-vulnerable test
   (test passes when a production branch is deleted): a ticket whose
   `Mutation policy:` names that scope FAILs verify with the
   surviving mutant enumerated (file, line, mutation) (integration
   test).
2. [ ] Same fixture with the test corrected to exercise the
   production path: verify PASSes and the report records zero
   surviving mutants in scope (integration test).
3. [ ] A ticket with no `Mutation policy:` section skips the plane,
   and the verify report says so explicitly (test).
4. [ ] Budget: a scope engineered to exceed the configured wall-time
   bound FAILs with `mutation-budget-exceeded`, with no partial pass
   recorded (test; bound may be set artificially low for the
   fixture).
5. [ ] Ticket lint: a malformed `Mutation policy:` section (path
   outside declared deliverable paths, or unparseable scope line)
   produces an intake finding (lint-rule test).
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Workspace-wide mutation runs or coverage-style mutation scores —
  scope is always the ticket's declared paths, verdicts are binary.
- Mutation tooling for non-Rust profiles (profile-dispatched;
  registered with their profiles per ADR-0013).
- Tier-based mandatory mutation policy defaults (later policy
  decision once run-cost data exists).
- Property-based testing and invariant harness specs (the phase-C
  design: architect-emitted harness specs, TLA+ for Gate D — separate
  future tickets).

## 5. Permitted new dependencies

**cargo-mutants** (pinned version), as an execution-plane tool
installation only — not a workspace crate dependency. No new crate
dependencies.
