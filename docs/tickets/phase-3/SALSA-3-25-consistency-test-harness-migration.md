# SALSA-3-25 — Fix gated consistency test: missing gh/0002 migration in harness

**Sprint:** 3 / W2 · **Priority:** P2 · **Effort:** XS · **Status:** MERGED
PROPOSED

**Depends on:** nothing to build; **RESERVED as the SALSA-3-24 AC5
dogfood target** — this ticket must be executed through the in-factory
execution loop once plan execution closure lands, not via the D4
architect-subagent carve-out. Touches `crates/salsa-cli/**` (one gated
test's harness) and `docs/reports/phase-3/`.

**Spec basis:** standing defect first observed during SALSA-3-18/3-20
builder DoD runs (pre-existing at base on every branch since the
gh/0002 migration landed); SALSA-3-24 AC5 (a real factory ticket
member through the loop).

## 1. Why

The gated test
`execution_consistency_cli_validates_result_tree_bindings_end_to_end`
in `crates/salsa-cli/src/main.rs` builds its scratch database from an
inline list of `include_str!` migrations that was not updated when
`crates/gh/migrations/0002_publication_target.sql` was added. Against
a fresh scratch database the test fails with `column "target" does not
exist` before exercising anything it is meant to verify. The failure
is masked in default runs (the test is DB-gated) and has been
documented and skipped-around by every builder since. A gated test
that cannot pass is worse than no test: it trains people to ignore the
gate.

## 2. Required change

1. Add `crates/gh/migrations/0002_publication_target.sql` to the
   test harness's inline migration list, in migration order, matching
   how the live `salsa migrate` registry orders it.
2. If the harness's migration list exists in more than one gated test
   or shared helper in that file, fix every instance the defect
   affects — but only within `crates/salsa-cli/**`.
3. No behavioral change to the code under test, no new tests, no
   migration changes; this is strictly a test-harness repair.

## 3. Acceptance criteria

1. [ ] The gated test passes against a throwaway postgres (ports
   15990–15996 convention), demonstrated in the exit note with the
   test invocation and result.
2. [ ] The harness migration list matches the live migration
   registry's set and order for the crates it includes (exit note
   cites both).
3. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`
   (ungated), plus the gated test itself.
4. [ ] Exit note in `docs/reports/phase-3/`.

## 4. Out of scope

- Any change to `crates/gh/migrations/**` or the migration registry.
- Refactoring the harness to derive its list from the registry
  (worthwhile, but a separate ticket if ever).
- Un-gating the test or changing gating conventions.

## 5. Permitted new dependencies

None.

## 6. Amendment

(amended 2026-12-01, architect ruling after live execution escalation
`01a22f13-e055-7294-835b-4c7967fbf85b`; gap #38)

- **Every plan member must produce at least one commit beyond the
  pinned base.** The execution plane's acceptance contract requires a
  workload commit (the result tree must differ from the base);
  read-only or evidence-only members cannot be accepted. A live
  dogfood run proved the deadlock: the converged plan's discovery
  member forbade any commit, the stage agent obeyed the plan, and the
  machinery correctly escalated with "workload produced no commit
  beyond the pinned base" ($2.04 spent, two review/fix iterations).
- **Discovery findings are delivered inside commit-producing
  members.** Any pre-implementation fact-finding this ticket needs is
  performed within a member that also commits its deliverable — for
  example, a single member that verifies the harness facts, applies
  the §2 repair, and commits the fix together with the §3 exit note.
  Standalone no-commit discovery members are forbidden in this
  ticket's decomposition.
- This does not change §2 scope, §3 acceptance criteria, or §4
  exclusions.
