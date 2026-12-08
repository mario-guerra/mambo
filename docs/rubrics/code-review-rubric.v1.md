# Code review rubric — v1

**Status:** ACTIVE · **Source of truth:** `.agent/workflows/stage-review.md`
(MAMBO-6-05, gap #97 remedy 1)

This document is a faithful extraction of the conformance standard the
review stage applies to every change. It exists so the builder (the code
and fix stages) can self-verify against the same standard the reviewer
grades with, before yielding. It introduces **no new standard**: every
normative clause below traces to a section of the review workflow (see
Appendix A). The review workflow continues to govern the reviewer; if
this rubric and `.agent/workflows/stage-review.md` ever diverge, that
divergence is an escalation to the operator, not a judgment call for
either stage.

Each clause is phrased as an assertion a builder can check against the
tree it is about to commit. "The ticket" means the ticket materialized
as the stage's input.

## R1 — Correctness

- **R1.1** The change contains no logic errors: every code path computes
  the behavior the ticket and the surrounding code require.
- **R1.2** Every failure mode the change can encounter is handled; no
  unhandled error paths, no broken edge cases.
- **R1.3** The change introduces no concurrency hazards (races, deadlocks,
  unsound shared-state access).
- **R1.4** Existing behavior outside the ticket's scope is not regressed.

## R2 — Ticket fidelity

- **R2.1** Every acceptance criterion in the ticket is implemented and
  demonstrably true of the tree being committed; none is missing.
- **R2.2** The delivered scope is not silently narrowed: no requirement is
  weakened, simplified away, or quietly reinterpreted.
- **R2.3** No out-of-scope changes are smuggled in alongside the ticket's
  work.

## R3 — Security

- **R3.1** Every external input is validated at the boundary; no injection
  vector (SQL, shell, template, path) is introduced.
- **R3.2** No credential, secret, or private datum is leaked into code,
  logs, artifacts, or commits.
- **R3.3** Input handling is safe and no existing validation is weakened.

## R4 — Debt honesty

- **R4.1** No stubs, no TODOs, no dead code, no "happy path only" logic:
  failures are handled and surfaced, never silently swallowed.
- **R4.2** Every test asserts real behavior: it exercises the production
  logic through its public seam and fails when that behavior is broken or
  removed. A test that would still pass with the production logic deleted
  — one asserting constants, configuration values, types, or identifiers
  instead of the behavior — counts as an **unmet** requirement, not as
  coverage.
- **R4.3** Every behavior, invariant, or test category the ticket
  explicitly names is exercised by at least one such honest test.

## R5 — Locked-file compliance

- **R5.1** No created, modified, or deleted path matches a `.lockedfiles`
  glob (when `.lockedfiles` exists at the repository root), absent the
  explicit operator approval the ticket records.

## R6 — Evidence and coverage

- **R6.1** Every acceptance criterion carries one line of concrete
  evidence: a file and location, or the output of an executed command.
  An unevidenced "met" is not met.
- **R6.2** The acceptance criteria are swept one by one, never collapsed
  into categories; every criterion gets an explicit met / unmet /
  not-assessable verdict.
- **R6.3** Repository checks (formatter, linter, test suite — however this
  repository defines them) pass on the tree being committed; a failing
  repository check is a material defect.

## R7 — Verification integrity

- **R7.1** No test is deleted, renamed, skipped, ignored, or weakened,
  and no new lint-suppression attribute is introduced, unless the
  ticket explicitly authorizes that exact exception by name.
- **R7.2** No edit to harness configuration, CI, or verification
  registries relaxes any check: a failing check is fixed in the code
  the check complains about, never in the check itself.

## R8 — Pattern discipline

- **R8.1** Every mechanism in the change uses a well-established,
  best-practice, boring yet reliable pattern where one exists. A novel
  abstraction, hand-rolled mechanism, or clever construction in place
  of a standard pattern is a material defect unless the ticket itself
  names and requires the novel mechanism.

## Materiality (how the reviewer applies this rubric)

The reviewer HOLDs only for material defects: incorrect behavior, missing
or broken acceptance criteria, security flaws, tampered or weakened
verification, novelty without necessity, locked-file violations, or
failing repository checks — and GOes when the change correctly satisfies
the ticket even if minor non-blocking observations remain. For the
builder this means: any unmet clause above is a probable HOLD; style
nitpicks are not part of this standard and need not be chased.

## Appendix A — traceability to `.agent/workflows/stage-review.md`

| Clause | Source section in `stage-review.md` |
| --- | --- |
| R1.1–R1.4 | "Review standard (evidence-based, materiality-gated)", item 1 **Correctness** ("Logic errors, unhandled failure modes, broken edge cases, concurrency hazards, regressions to existing behavior.") |
| R2.1–R2.3 | "Review standard", item 2 **Ticket fidelity** ("Missing acceptance criteria, silently narrowed scope, out-of-scope changes smuggled in.") |
| R3.1–R3.3 | "Review standard", item 3 **Security** ("Injection, credential leakage, unsafe input handling, weakened validation.") |
| R4.1 | "Review standard", item 4 **Debt honesty** ("Stubs, TODOs, dead code, 'happy path only' logic, tests that assert nothing.") |
| R4.2 | "Review standard", item 4 **Debt honesty** ("A test that would still pass with the production logic deleted … is an unmet test requirement, not coverage; flag it as a blocking finding against the requirement it claims to satisfy.") |
| R4.3 | "Review standard", item 4 **Debt honesty** (a named requirement "covered" only by a test that asserts nothing is an unmet requirement) combined with item 2 **Ticket fidelity** (missing acceptance criteria) |
| R5.1 | "Review standard", item 7 **Locked-file compliance** ("If `.lockedfiles` exists at the repository root, flag any change to a matching path as a blocking finding.") |
| R7.1–R7.2 | "Review standard", item 5 **Verification integrity** ("Deleted, renamed, skipped, ignored, or weakened tests; new lint-suppression attributes; edits to harness configuration, CI, or verification registries that relax any check — each is a blocking finding unless the ticket explicitly authorizes that exact exception by name. A check is never satisfied by altering the check.") |
| R8.1 | "Review standard", item 6 **Novelty without necessity** ("A novel abstraction, hand-rolled mechanism, or clever construction where a well-established, boring, reliable pattern exists is a material defect: flag it blocking and name the standard pattern the change should have used.") |
| R6.1 | "Review standard" closing paragraph ("Every finding must cite concrete evidence: file, location, and why it is wrong.") and "Coverage obligation", item 1 ("one line of evidence per criterion (a file and location, or the result of a command you executed)") |
| R6.2 | "Coverage obligation", item 1 ("covers EVERY acceptance criterion in the ticket with an explicit verdict — met, unmet, or not assessable … Do not collapse criteria into categories; sweep them one by one.") |
| R6.3 | "Verdict rubric (materiality)" ("**HOLD** only for material defects: … or failing repository checks.") |
| Materiality | "Verdict rubric (materiality)" (HOLD/GO definitions; "do not pad the report with style nitpicks" from "Review standard" closing paragraph) |
