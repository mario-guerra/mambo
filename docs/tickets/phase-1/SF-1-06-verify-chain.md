# SF-1-06: `solo verify-chain` + daily timer  ⛔ gates P1 exit

**Sprint:** 2 · **Priority:** P0 · **Effort:** S · **Status:** DEFERRED UNTIL SF-1-05

## 1. Overview

The chain verifier from ADR-0007's verification bill: recompute the global
chain from stored bytes and report any break or seq discontinuity. A chain
nobody reads is a decoration — this plus its timer is what makes the
tamper-evidence claim checkable, and P1 exit is blocked until it exists.

## 2. Technical

Spec: ADR-0007 "Hash definition", "Verification cadence"; ref-arch §10
verification bill row "P1 exit".

- `solo verify-chain` subcommand (in `crates/solo-cli`, logic in
  `crates/evidence`): stream all `evidence_records` ordered by `seq`;
  assert seq starts at 1 and is gapless; recompute `record_hash` from
  stored bytes per the ADR-0007 formula; assert each `prev_record_hash`
  equals the previous `record_hash` (genesis = 64 zeros); assert the
  final link equals `chain_head`. Output: human-readable summary +
  `--json` machine mode; exit 0 clean, exit 1 any break, with the first
  broken seq named.
- Read path uses a read-only connection; verification never writes.
- **Daily timer:** a compose service (or host cron documented in
  `infra/compose/README.md` — prefer the compose service so the stack is
  self-contained) running `solo verify-chain --json` daily, writing the
  result to a log file and exiting nonzero on failure. "Page the
  operator" = the fail-closed semantics defined in ADR-0007: a failed
  verification is surfaced by the timer's nonzero exit + log; no alerting
  infrastructure is claimed.

## 3. Validation

- Tests: clean chain of N verifies; manually corrupt one stored byte (as
  `factory_migrate`, since the writer can't) → verifier reports that seq;
  delete a row as `factory_migrate` → gap reported; forged head (rollback
  head as migrate, append) → collision/break reported. Shared test vector
  from SF-1-05 passes.

## 4. Acceptance criteria

- [ ] Verifies the SF-1-05 test vector and a multi-record chain.
- [ ] Detects: byte corruption, deleted row (gap), head rollback fork.
- [ ] `--json` output stable (documented fields); exit codes as specified.
- [ ] Daily timer service in the compose stack, logging results.
- [ ] Runbook paragraph in `infra/compose/README.md`: what a failure
      means, immediate action (freeze ratchet — manual in P1 — and stop
      evidence export).

## 5. Dependencies

- Blocked by: SF-1-05. Blocks: SF-1-19 (P1 exit checklist).

## 6. Cross-boundary impact

Ratchet evaluation (Phase 2+) consumes this as a precondition per
risk-tiers; the P1 exit checklist (SF-1-19) runs it.

## 7. Permitted new dependencies

`clap` (for `solo-cli`), reuse SF-1-05's driver; nothing else.

## 8. Out of scope

External anchoring; automatic ratchet freezing (no ratchet exists in P1);
alerting/paging infrastructure (gap #22); repair tooling (a broken chain
is investigated, never "fixed" by tooling).
