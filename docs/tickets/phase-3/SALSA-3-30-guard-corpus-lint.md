# SALSA-3-30 — Ticket lint: guard tickets must require corpus validation

**Sprint:** 3 (backlog) · **Priority:** P2 · **Effort:** S · **Status:** PROPOSED
— do not dispatch before SALSA-3-27 and SALSA-3-28 are MERGED.

**Depends on:** SALSA-3-27 (ships the first repo-resident corpus test).

**Spec basis:** gap ledger row #46; operator ruling 2026-12-02 (every
operator catch becomes a permanent machine check); SALSA-3-27 takes
8–11 (AI review missed the only material guard false positive across
four escalations; a deterministic corpus probe caught it).

## 1. Why — the lesson is in prose, not in a gate

SALSA-3-27 proved two things at once: (a) deterministic publish guards
accrete false-positive classes unless validated against the live corpus
they police (gaps #43/#44), and (b) AI review cannot be relied on to
catch those classes (gap #46). The remedy — a repo-resident unit test
that walks `git ls-files` and asserts the guard refuses nothing on
main — currently exists only as one ticket's acceptance criterion.
Nothing stops the next guard ticket from omitting it.

## 2. Required change — a new intake lint rule

Extend the existing ticket lint (`crates/contracts`, exposed via
`ticket_lint_cli`) with a **guard-corpus rule**:

1. A declared list of guard source paths lives in configuration (v1:
   a const or small config table containing
   `crates/gh/src/admission.rs`; the mechanism must make adding paths a
   one-line change).
2. If a ticket's scope/changes section names any guard path, the lint
   REFUSES the ticket unless its acceptance criteria contain a
   corpus-validation criterion: a required unit test, named in the
   ticket, that enumerates the tracked corpus (`git ls-files`) for the
   file class the guard polices and asserts zero refusals/false
   positives on the current repository.
3. Detection is lexical and fail-closed: match guard paths as
   substrings of the ticket body's scope section; match the criterion
   by requiring both the token `corpus` and a backticked test name in
   the acceptance-criteria section. A guard-path ticket missing either
   is refused with a message citing gap #46.
4. Unit tests: a guard-touching ticket without the criterion is
   refused; the same ticket with the criterion passes; a non-guard
   ticket is unaffected; the real SALSA-3-27 ticket text passes.

## 3. Acceptance criteria

1. [ ] Lint refuses a ticket that names a configured guard path in scope
   but lacks a corpus-validation criterion (message cites gap #46).
2. [ ] Lint passes guard tickets that carry the criterion and passes all
   existing phase-3 tickets that do not touch guard paths.
3. [ ] SALSA-3-27's final ticket text passes the rule as-is.
4. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
   warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Changing any guard implementation.
- Generalizing to non-Rust corpora (tracked as gap #47 / language
  profiles).
- Retroactive lint of merged tickets.

## 5. Permitted new dependencies

None.
