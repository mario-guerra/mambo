# MAMBO-3-49 — Execution loop: deterministic verify stage (green-and-clean before review)

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** M ·
**Status:** MERGED (`ab9c77c`) — first of the harness-first series
(3-49 verify stage, 3-50 test-integrity guards, 3-51 mutation
testing), deliberately split M-sized per the SALSA-3-36 XL lesson
(evidence seq 445).

**Depends on:** nothing in flight. Touches
`crates/orchestration/src/execution/machine.rs` (stable since
SALSA-3-45); coordinate landing order with MAMBO-3-46 only at merge
time (different files, no semantic overlap).

**Spec basis:** ADR-0013 (verification profiles — Draft, operator
ratification pending; this ticket implements its mechanical core and
does not depend on the tier list beyond the Rust profile);
ADR-0003 (deterministic stages run no model); the deterministic
test-command registry pattern
(`crates/orchestration/src/execution/test_commands.rs`,
`config/test-commands.v2.toml`, SALSA-3-43); the frozen stage-contract
shape (`contracts/stages/test.v0.json` as the deterministic
exemplar); operator rulings 2026-12-08 (harness-first session): the
verify bar is "all suites green AND clean — zero warnings", agents
fix forward, and a verify failure is never fixed by altering the
check.

---

## 1. Why — review is the most expensive linter in the factory

Across MAMBO-3-46's nine rounds and the MAMBO-10-0x era, roughly 70 %
of blocking review findings were mechanically checkable: lint and
format debt, test theatre, invalid fixtures, abbreviated transcripts.
Each one consumed a bounded review-hold loop and $0.4–0.6 of
adversarial-review spend to catch what a compiler flag catches for
free. Review holds are the scarcest resource in the execution loop —
exhaustion escalates to a human. A deterministic verify stage between
the builder and the reviewer returns review to its actual job:
judgment findings (loader conflation, terminal topology), which the
record shows it catches well.

## 2. Required change

1. **New stage contract `contracts/stages/verify.v0.json`** — kind
   `deterministic`, modeled on `test.v0.json`: inputs `workspace`,
   `patch`, and a resolved `verify-command.v1` artifact; expected
   output `verify-report.v1`; verdict `pass-fail` with
   `route_on_hold: "fix"`; its `max_loops` is the verify-fail loop
   budget (set 3 — same order as the review budget;
   discovery may adjust with rationale in the report); no model
   route, no skill, `max_format_repairs: 0`.
2. **Verification-profile registry `config/verification-profiles.v1.toml`**,
   loaded by a new module patterned exactly on `test_commands.rs`:
   version-gated (`verification-profiles.v1`), exact repository-key
   lookup, fail-closed on absent/duplicate/malformed entries BEFORE
   dispatch, resolved list CAS-persisted at dispatch, no model ever
   selects or edits a verify command. Each entry names a profile id
   and an ORDERED command list `{argv, cwd}` whose clean-pass
   criterion is exit 0 with the harness's own warnings-as-errors
   flags doing the "clean" half. Ship the entry for this repository:
   Rust profile — `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, all with cwd `crates/`.
3. **State-machine routing**
   (`crates/orchestration/src/execution/machine.rs` and wiring):
   `code → verify`, `fix → verify`; verify PASS routes to `review`;
   verify FAIL routes to `fix` **without consuming a review-hold
   loop** (review attempts and verify failures are separately
   budgeted counters, as review-HOLD and test-FAIL already are);
   verify-fail budget exhaustion escalates with the standard
   escalation shape. The post-review `test` stage is unchanged — it
   remains the final pre-publication gate and will normally be green
   on arrival.
4. **`verify-report.v1` artifact**: machine-readable per-command
   results (argv, cwd, exit status, duration, output digest) plus the
   full captured output, CAS-persisted and chain-recorded as stage
   evidence. The review stage's input set gains the verify report, so
   reviewers receive proof of green-and-clean instead of re-deriving
   it.

## 3. Acceptance criteria

1. [ ] A candidate patch that fails `cargo fmt --check` (fixture)
   routes code → verify(FAIL) → fix, and the run's review-attempt
   counter is unchanged by the verify failure (workflow test).
2. [ ] A clean candidate routes code → verify(PASS) → review, and the
   review stage input contains the `verify-report.v1` artifact
   (workflow test).
3. [ ] Verify-fail budget exhaustion (contract `max_loops`
   consecutive FAILs) escalates with the named reason; the
   escalation is chain-recorded (workflow test).
4. [ ] Registry loader: absent repository key, duplicate key,
   malformed TOML, and a superseded/unknown version string each fail
   closed BEFORE dispatch with distinct errors (unit tests, mirroring
   the `test_commands.rs` suite).
5. [ ] The resolved verify-command list is CAS-persisted at dispatch
   and the report's per-command results carry output digests
   (integration test over fixtures; no live database dependency).
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Test-integrity guards (inventory regression, suppression) — ticket
  MAMBO-3-50, which runs inside this stage.
- Mutation testing — MAMBO-3-51.
- Greenfield scaffold templates and non-Rust profile entries — the
  registry format supports them; only this repository's entry ships
  here (ADR-0013 owns the tier list).
- Ticket-lint deliverable-path → profile mapping (lands with
  MAMBO-3-50's lint changes).
- Any change to stage skills or review rubric text
  (`.agent/workflows/*` is T3-locked; the "boring patterns" prose
  plane is an operator-landed companion change, not factory work).
- Any change to the post-review `test` stage or its registry.

## 5. Permitted new dependencies

None. The runner already executes deterministic command lists
(`test` stage); the registry loader, state machine, and evidence
machinery all have in-repo precedents.
