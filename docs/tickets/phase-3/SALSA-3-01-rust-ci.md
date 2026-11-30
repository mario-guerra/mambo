# SALSA-3-01 — Rust CI: DoD on every PR and push *(direct)*

**Sprint:** 3 / W0 · **Priority:** P0 · **Effort:** S · **Status:** MERGED (26df5c4; AC2/AC3 run URLs pending operator CI trigger — see exit note)

**Depends on:** nothing. Touches `.github/workflows/*` **under the
Amendment A1 T3 exception** (this ticket and SALSA-3-02 only) and may
add a repository-root helper script if the workflow needs one.

**Spec basis:** audit rows 1.14 and 3.10
(`docs/audit/audit-report-2026-11-29.md`); remediation plan rows 1.14
/ 3.10 (`docs/audit/remediation-plan-2026-11-29.md`); Phase-3 SCOPE
W0-1.

## 1. Why

The Definition of Done (`cargo fmt --check`, clippy `-D warnings`,
workspace tests, ajv contracts suite) has been enforced only on the
operator's laptop for the entire project history. Verified fact:
`.github/workflows/` contains exactly one file, `contracts.yml`, which
runs only the ajv contracts suite. Nothing runs the Rust toolchain in
CI, so a regression that never crosses the operator's machine is
invisible. W0-1 makes CI the source of truth for the DoD; every later
W0 ticket is then independently enforced.

## 2. Verified facts (build against these)

- The Rust workspace lives under `crates/` with its own `Cargo.toml`,
  `Cargo.lock`, and `rust-toolchain.toml` (toolchain is pinned —
  read it, do not restate a version in the workflow).
- The ajv suite runs from `contracts/tests` and is already exercised
  by `contracts.yml` — read that file for the invocation.
- The DoD commands run **from `crates/`**, not the repository root.

## 3. Required change

One new workflow (e.g. `.github/workflows/rust-ci.yml`) triggered on
every pull request and every push to `main`, running on
`ubuntu-latest`:

1. `cargo fmt --check` from `crates/`;
2. `cargo clippy --workspace --all-targets -- -D warnings` from
   `crates/`;
3. `cargo test --workspace` from `crates/`;
4. the ajv contracts suite (either by invoking the same commands
   `contracts.yml` uses, or by keeping `contracts.yml` authoritative
   and leaving it untouched — builder's choice, but the four DoD legs
   must all gate PRs after this ticket).

Use the pinned toolchain from `rust-toolchain.toml` (actions-rust or
plain `rustup` honoring the file). Add Cargo caching
(`actions/cache` or `Swatinem/rust-cache`) so the suite completes in
reasonable wall time. No secrets are required; grant the workflow
read-only `contents` permission explicitly.

## 4. Acceptance criteria

1. [x] The workflow exists, triggers on `pull_request` and `push` to
   `main`, and runs all four DoD legs from the correct directories.
2. [ ] Evidence of a red run: a deliberately broken change (e.g. a clippy
   warning) on a scratch branch fails the workflow; the failing run
   URL or log excerpt is pasted into the exit note in
   `docs/reports/phase-3/`. The scratch branch is deleted afterwards.
3. [ ] Evidence of a green run on the ticket branch itself.
4. [x] Remediation plan rows 1.14 and 3.10 flipped to
   `REMEDIATED (pending re-audit)` with the run URLs as verification
   evidence, in the same commit.
5. [x] DoD green locally from `crates/` (fmt, clippy, tests) and ajv suite
   from `contracts/tests`.

## 5. Out of scope

gitleaks / cargo-deny (SALSA-3-02); coverage, release builds, artifact
uploads; macOS/Windows runners; branch-protection settings (operator
console action, not a repo file); any change to `contracts.yml`
behavior.

## 6. Permitted new dependencies

None in the Rust workspace. GitHub Actions from the marketplace are
permitted for toolchain install and caching only (pin by major
version or SHA).
