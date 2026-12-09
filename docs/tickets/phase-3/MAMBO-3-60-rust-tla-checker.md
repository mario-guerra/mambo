# MAMBO-3-60 — Evaluate tla-checker (pure Rust) as the Gate D model-check runner

**Sprint:** 3 · **Priority:** P2 · **Effort:** S ·
**Status:** MERGED (`4b821f5`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** MAMBO-3-54 (the TLA+ spec, configs, and `make tla`
runner this ticket evaluates an alternative checker for).

**Spec basis:** operator direction (mario-guerra, 2026-12-08): avoid
foreign-language toolchain dependencies where possible; MAMBO-3-54
flagged decisions (pinned host-tool posture).

---

## 1. Why — the Java runtime is the factory's only non-Rust toolchain

MAMBO-3-54 landed the TLA+ spec of the Gate D decomposition machine,
checked by TLC — which requires a Java runtime. `tla-checker`
(crates.io, repo fabracht/tla-rs, MIT OR Apache-2.0) is a TLA+ model
checker written in pure Rust: v0.24.11 (2026-10-28), 77 releases since
2026-02, active, ships a `tla` CLI, installable with `cargo install`.
Pure Rust would make cargo the whole toolchain story.

It is, however, pre-1.0, young, and single-maintainer, versus TLC's 25
years of production use. A verification tool's value is trust, so
adoption must be differential: it earns the default-runner seat only by
agreeing with TLC on our spec, and TLC stays available as the
cross-check.

## 2. Required change

1. **Differential evaluation**, documented in
   `docs/reports/phase-3/MAMBO-3-60-verified-facts.md`:
   - Run `tla-checker` (pinned version) over `specs/tla/GateD.tla` with
     `GateD.cfg`: must report zero violations and a state count
     reconcilable with TLC's (80 distinct; any difference explained).
   - Run it with `GateD_round11.cfg`: must refute
     `RoundElevenPathUnreachable` with a witness trace equivalent to
     TLC's.
   - Record feature coverage honestly: liveness under weak fairness
     (`Termination`), constant overrides, invariant reporting, exit
     codes. Any gap is a finding, not a workaround.
2. **If parity holds:** switch `scripts/tla-check.sh` to use
   `tla-checker` as the default runner — installed via
   `cargo install --locked tla-checker@<pinned-version>` with the
   version pinned in the script — and demote TLC to an optional
   cross-check mode (`TLA_CHECK_RUNNER=tlc`), keeping the pinned-jar
   logic intact. `make tla` then needs no Java by default.
3. **If parity fails** (missing liveness, wrong verdicts, unusable
   traces): no switch. The report records the exact gaps, the script is
   untouched, and the ticket closes as an evaluation with a
   re-evaluation trigger (next major release of the crate).
4. Update `specs/tla/REFINEMENT.md`'s run instructions to match the
   outcome.

## 3. Acceptance criteria

1. [ ] The verified-facts report contains both runners' verdicts, state
   counts, and traces for both configs, plus the feature-coverage
   table.
2. [ ] On parity: `make tla` completes green with no Java on PATH,
   using only the pinned `tla-checker`; `TLA_CHECK_RUNNER=tlc` still
   runs the TLC path; both paths fail nonzero on an injected
   terminal-table mutation (spot-check, reverted byte-identically).
3. [ ] On no-parity: `scripts/tla-check.sh` byte-identical; the report
   names each blocking gap with the exact failing invocation and
   output.
4. [ ] The pinned version is recorded in the script (parity) or report
   (no-parity); `Cargo.toml`/`Cargo.lock` in the workspace unchanged.

## 4. Out of scope

- Any change to the spec's properties or the Rust implementation.
- Removing the TLC path, even on full parity — two independent checkers
  agreeing is stronger collateral than one.
- The crate's MCP server or any always-on service.
- CI wiring (same deferral as MAMBO-3-54).

## 5. Permitted new dependencies

None in the Rust workspace. `tla-checker` is a host-tool candidate
only, installed via `cargo install --locked` at a pinned version —
never a crate dependency, mirroring the MAMBO-3-54 TLC posture.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green (the
checker is never invoked by cargo test). `make tla` run once end-to-end
in whichever configuration the evaluation lands on.

## 7. Commit

Exactly one commit: `MAMBO-3-60: evaluate pure-Rust tla-checker as the
Gate D model-check runner`. No trailers.
