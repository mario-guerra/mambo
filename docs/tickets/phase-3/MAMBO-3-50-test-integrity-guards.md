# MAMBO-3-50 — Verify stage: test-integrity guards and report-evidence lints

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** M ·
**Status:** MERGED (`2a4d8e6`) — second of the harness-first series (3-49
verify stage, 3-50 this, 3-51 mutation testing).

**Depends on:** MAMBO-3-49 (the verify stage these guards run
inside).

**Spec basis:** ADR-0013 (the verification surface is tamper-guarded,
refuse-by-default); the SOLO protocol 'test' workflow, upgraded from
honor system to machine enforcement (operator-stated 2026-12-08: the
agent "was not allowed to delete tests or alter the conditions, only
apply correct fixes"; the verify plane "needs to be at least that
strong or stronger"); the recurring review-finding catalog
(mutation-vulnerable and theatrical tests — three recorded
occurrences of the production-path class; invalid fixtures; ellipsized
transcripts); the ticket-lint rule framework
(`crates/contracts/src/ticket_lint.rs`).

---

## 1. Why — green is meaningless if the tests can be quietly weakened

MAMBO-3-49 makes green-and-clean a machine gate, which immediately
creates the next incentive: make the gate easier instead of the code
better. The SOLO protocol forbade that by instruction; a factory must
forbid it by construction. Every recorded instance of the pattern —
tests deleted, ignored, de-fanged, or aimed at internals instead of
the production path; fixtures that do not satisfy their declared
shape; report transcripts abbreviated past auditability — was caught
late by expensive review or by the operator. These guards make the
whole class a deterministic verify FAIL with a single, human-visible
escape hatch.

## 2. Required change

1. **Test-inventory regression guard** (runs inside verify, after the
   green-and-clean commands): enumerate the test inventory at the
   base commit and at the candidate via the harness's own listing
   (for the Rust profile: `cargo test --workspace -- --list` parsed
   deterministically). Any removed or renamed test, any new
   `#[ignore]`, and any test newly excluded by cfg/feature gating is
   a verify FAIL — unless the ticket carries an
   `Authorized test removals:` section that names each affected test
   exactly. That section is a planning-time human decision: ticket
   lint (`crates/contracts/src/ticket_lint.rs`) learns the section as
   optional, with a lintable shape (one fully qualified test path per
   line); the guard consumes the parsed list. Unlisted removals fail
   even when the suite is green.
2. **Suppression guard** (diff-based, refuse-by-default): the
   candidate patch FAILs verify if it introduces new lint-suppression
   attributes (`#[allow(…)]`, `#![allow(…)]`, `#[expect(…)]`) on
   changed lines, or touches the verification surface itself —
   `config/verification-profiles.v1.toml`,
   `config/test-commands.v2.toml`, `.cargo/`, `rust-toolchain*`,
   `deny.toml`/lint-table entries in workspace manifests — unless the
   ticket's declared deliverable paths explicitly include the touched
   file (the `.lockedfiles` philosophy applied to the verification
   surface: the check is never altered by the code it checks).
   Guard findings name the exact line and rule, machine-readable in
   the verify report.
3. **Report-evidence lints** (deterministic, over the builder's
   committed report and fixtures): (a) *transcript completeness* — a
   committed stage report whose fenced command-output blocks contain
   elision markers (`…`, `...` on otherwise-truncated lines, or
   declared-length mismatches) FAILs; (b) *fixture validity* —
   fixtures referenced by tests must satisfy their declared shape
   (git-repo fixtures are real repositories; ref fields are 40-hex)
   via a small extensible validator registry. Both lint classes
   recorded per-finding in `verify-report.v1`.
4. **Ticket lint: deliverable-path → profile mapping** (ADR-0013
   item 7): every declared deliverable path must map to exactly one
   registered profile key (tier-1 or artifact); unmapped paths are a
   lint finding at intake, fail-closed. Ship the mapping for this
   repository's layout.

## 3. Acceptance criteria

1. [ ] A candidate that deletes a test (fixture) FAILs verify naming
   the test; the same candidate with a ticket whose
   `Authorized test removals:` section names it PASSes the guard
   (workflow tests).
2. [ ] A candidate adding `#[ignore]` to an existing test FAILs; a
   renamed test FAILs as removal+addition unless authorized (tests).
3. [ ] A candidate introducing `#[allow(dead_code)]` on a changed
   line FAILs with the line named; a candidate editing
   `config/verification-profiles.v1.toml` without declaring it as a
   deliverable path FAILs (tests).
4. [ ] Transcript-completeness lint: a committed report fixture with
   ellipsized command output FAILs; a complete report PASSes (tests).
5. [ ] Fixture-validity lint: a non-git directory posing as a repo
   fixture and a non-40-hex ref each FAIL with distinct findings
   (tests).
6. [ ] Ticket lint: a ticket with a malformed
   `Authorized test removals:` entry and a ticket with a deliverable
   path mapping to no profile each produce intake findings
   (lint-rule tests in the existing framework).
7. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Mutation testing (MAMBO-3-51) — the backstop for weakened-assertion
  tampering these guards cannot see syntactically.
- Semantic assertion-weakening detection (an `assert_eq!` relaxed to
  `assert!(x.is_ok())` with no inventory change) — mutation testing
  is the honest tool for that class; no heuristic diff rule here.
- Stage-skill / review-rubric prose ("boring patterns" plane) —
  T3-locked, operator-landed companion.
- Guards for non-Rust profiles (the guard trait is
  profile-dispatched; only the Rust implementation ships).

## 5. Permitted new dependencies

None. Diff inspection, TOML/markdown parsing, and the lint framework
all exist in-workspace.
