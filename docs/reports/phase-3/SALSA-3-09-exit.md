# SALSA-3-09 exit note — Discovery-first planning skill

**Date:** 2026-11-29 · **Branch:** `build/salsa-3-09` ·
**Authority:** SCOPE.md Amendment A3 extension (operator T3 grant,
2026-11-29), escalations E3-02/E3-03.

## What changed

Exactly the four granted files, plus this exit note:

1. **`.agent/workflows/architect.md`** — added an
   **unverifiable-obligation rule** inside the Phase 0 section
   (immediately after the "Skipping this phase…" paragraph, before the
   section divider). It (a) names the forbidden behavior — emitting a
   plan that defers Phase-0 verification to a future addendum,
   amendment, or later inspection — and (b) mandates the
   discovery-first decomposition: sub-ticket 1 is a read-only
   discovery task delivering a verified-facts report with `file:line`
   citations discharging each unmet obligation; all implementation
   sub-tickets are explicitly gated on that report; the plan
   enumerates which obligations were unmet and which discovery outputs
   discharge them. Six lines inserted; no existing line changed or
   removed.
2. **`.agent/workflows/revise.md`** — one additive sentence appended
   at the end: when a critique finding demands verification the
   reviser cannot perform from its inputs, restructuring the plan into
   the discovery-first shape **is** the minimal compliant edit;
   re-asserting deferred verification is never acceptable. The
   pre-existing final line is byte-identical; the only diff artifact
   on it is the moved no-newline-at-EOF marker (a trailing newline now
   follows it before the appended sentence).
3. **`contracts/stages/architect.v0.json`** — `skill_ref.content_hash`
   repinned (value-only change).
4. **`contracts/stages/revise.v0.json`** — `skill_ref.content_hash`
   repinned (value-only change).

## Content hashes (verified with `shasum -a 256`)

| Skill | Old hash | New hash |
|---|---|---|
| `.agent/workflows/architect.md` | `sha256:58b637923fc96b69adf09a90b50bd931e599b4bd360c2938ecc43d34b4d82d11` | `sha256:f667607843db2330fcad2204305cf577e8280cd5aba0698e6c773024fc7bb91b` |
| `.agent/workflows/revise.md` | `sha256:535347c1526808aadc8a7f32b6f8e4450a02cdc1fb5028ff6a15f193c26d3004` | `sha256:0b4031f53317b12ed8a4689404e2a5edaaa08b39932f352c2ce28328b3ba7ad9` |

Old hashes were re-verified against the pre-edit working-tree files
before editing (both matched their contract pins). After editing, both
contract pins were re-checked against the recomputed file hashes:
**match=YES** for both.

## Hash-verification evidence (AC2)

- Existing stage-runner skill-hash tests ran green:
  `tests::skill_hash_mismatch_is_a_tooling_defect` and
  `tests::edited_stage_skills_load_with_their_repinned_hashes` — both
  `ok` (3 passed in the `skill`-filtered run). Note: the latter test
  pins code/review/fix (SALSA-3-07's skills), not architect/revise;
  extending it would touch `crates/stage-runner/src/lib.rs`, which is
  outside this ticket's four-file grant, so per the ticket ruling the
  architect/revise repins are evidenced by the recomputed-hash table
  above (same `sha256:<hex>` format and comparison `load_skill`
  performs at `crates/stage-runner/src/lib.rs:207`) plus the ajv suite
  result below.
- ajv contracts suite (from `contracts/tests`: `npm ci && npm test`):
  all four suites green — schema-invariants (v0), v1, v2
  (`48 passed, 0 failed`), and policy-consistency
  (`5 passed, 0 failed`). Exit code 0.

## Definition of Done (run from `crates/`)

| Command | Result |
|---|---|
| `cargo fmt --check` | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 (`Finished dev profile`) |
| `cargo test --workspace` | exit 0, all suites `0 failed` |
| ajv suite (`contracts/tests`: `npm ci && npm test`) | exit 0, `48 passed, 0 failed` + `5 passed, 0 failed` |

## Acceptance criteria

1. **Strictly additive skill edits — PASS.** `git diff` on
   `architect.md` shows insertions only. `revise.md` shows the
   appended sentence; the pre-existing final line is byte-identical
   (the no-newline-at-EOF marker moved because a newline now follows
   the original last line — no directive text changed or removed).
2. **Hashes repinned, ajv green, hash verification cited — PASS.**
   See tables above.
3. **No file outside the four touched — PASS.** Diff is exactly the
   four granted files plus this exit note
   (`docs/reports/phase-3/` is the builder-writable deliverable path).
4. **DoD green from `crates/` — PASS.** Table above.

## Out of scope (untouched, per ticket §7)

`critique.md`, the critique gate, iteration budgets, escalation
thresholds, stage-contract fields other than the two `content_hash`
values, the Standard Specification Schema in `architect.md`, durable
intake (E3-01).

## Post-merge validation (not builder-owned)

SALSA-3-04 and SALSA-3-08 regression re-plans against the updated
skills, recorded against E3-02/E3-03 in
`docs/reports/phase-3/escalations.md`.
