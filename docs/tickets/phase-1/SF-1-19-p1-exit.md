# SF-1-19: P1 exit — dogfood run + exit checklist

**Sprint:** 4 · **Priority:** P0 · **Effort:** S · **Status:** DEFERRED UNTIL SF-1-06, SF-1-07, SF-1-08, SF-1-09, SF-1-18 (and transitively all others)

## 1. Overview

Close Phase 1 by its own definition: the factory plans one of its own
Phase 2 features end-to-end with evidence (ref-arch §10), and every
P1-gating verification-bill item is demonstrated green against that run —
not against fixtures.

## 2. Technical

Spec: ref-arch §10 (P1 exit gate + verification bill row); this directory's
README (exit section).

- **Dogfood run:** submit a real request envelope via `POST /requests`:
  "plan the implementation of SF-2 execution-loop ticket decomposition"
  (or another Phase 2 feature the operator names at run time — the
  request's `purpose` records which). Target: this repository,
  `linux-container` plane. Let the full loop run against live Luna/Terra
  through the   gateway. Operator reviews the planning package and approves or
  escalates (on acceptance: `acceptance_basis: ["human-verdict"]`, with
  the approval recorded as a decision on the `plan-approval` surface).
- **Exit checklist** — a committed report
  (`docs/reports/phase-1/SF-1-19-exit-report.md` — reports dir is
  writable; ticket files are T3-locked) with command output
  for each line, run against the live store containing the dogfood
  evidence:
  1. `solo verify-chain` clean (SF-1-06), and the daily timer has ≥1
     logged successful scheduled run.
  2. No-UPDATE/DELETE conformance test green against the live database
     (SF-1-07).
  3. `solo check consistency <request_id>` clean for the dogfood request
     — contract↔evidence and evidence↔span↔attribution including
     span-ids (SF-1-18/08).
  4. `solo evidence <request_id> --verify` returns the envelope, chain
     verified (SF-1-09).
  5. Terminal envelope validates against `evidence-envelope.v0` (via the
     contracts crate validator).
  6. Economics sanity: `budget_utilization ≤ 1.0`, cache-hit rate
     reported per invocation, total cost stated.
  7. Workspace hygiene: `cargo fmt --check`, clippy `-D warnings`,
     `cargo test --workspace`, and the ajv suite 64/64 — all green at
     the exit commit.
  8. Runtime role check: the running services connect as
     `factory_writer`; `factory_migrate` is not in any runtime
     configuration (wiring review, recorded as a checklist line).
- Any red line = Phase 1 is not done; fix via a normal ticket, re-run.

## 3. Validation

The checklist **is** the validation. Every line carries pasted command
output with the dogfood request id visible.

## 4. Acceptance criteria

- [ ] Dogfood planning request completed with a chained, verified,
      consistent evidence envelope and an operator-reviewed planning
      package.
- [ ] All eight checklist lines green in the committed exit report.
- [ ] Exit report cites the dogfood request id and the exit commit hash
      by subject + tree hash (per the repo's anchoring rule).

## 5. Dependencies

- Blocked by: SF-1-06, SF-1-07, SF-1-08, SF-1-09, SF-1-18 (transitively:
  all of Phase 1). Blocks: Phase 2 ticket authoring.

## 6. Cross-boundary impact

The approved planning package seeds Phase 2's ticket set. The exit report
is publishable collateral — write it to be read.

## 7. Permitted new dependencies

None.

## 8. Out of scope

Starting any Phase 2 implementation; ratchet changes (no promotion occurs
at P1 exit — the ratchet needs ≥30 outcomes and its own preconditions);
performance tuning; publishing/blog collateral (separate effort).
