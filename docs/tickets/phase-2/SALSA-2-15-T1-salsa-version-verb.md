# SALSA-2-15-T1: `salsa version` verb with build provenance

**Parent:** SALSA-2-15 (Phase 2 exit dogfood target) · **Effort:** S
**Status:** DONE — built BY the factory (request
`01a21e49-819c-7b26-baaa-d6a2cadb9a1a`); draft PR #1 open. Per
SALSA-2-15 §3 the PR stays a draft; merging is a separate operator
decision.

## 1. Overview

Operators reading evidence need to know which binary produced it. Add a
`salsa version` subcommand that reports the CLI's own build provenance.

## 2. Requirements

- **FR1** `salsa version` prints one human-readable line containing the
  crate version (from `CARGO_PKG_VERSION`) and the git commit SHA the
  binary was built from.
- **FR2** `salsa version --json` emits exactly one JSON object
  `{"version": "<semver>", "git_sha": "<sha-or-unknown>"}` on stdout and
  nothing else.
- **FR3** The git SHA is captured at compile time via a build script
  (`crates/salsa-cli/build.rs`) that runs `git rev-parse HEAD`; when git
  or the repository is unavailable at build time the value is the
  literal `unknown` — the build itself never fails for that reason.
- **FR4** Exit code 0 in all cases; no network, no database, no
  environment variables consulted.

## 3. Constraints

- Paths: `crates/salsa-cli/**` only (plus `crates/Cargo.lock` if the
  build script changes metadata — it must not add dependencies).
- **No new dependencies.** The build script uses `std::process::Command`
  only. JSON output is assembled with the already-present `serde_json`.
- No frozen contract, schema, locked file, or existing CLI verb is
  touched beyond registering the new subcommand in `main.rs`.

## 4. Acceptance criteria

- **AC1** `salsa version` prints version and SHA per FR1.
- **AC2** `salsa version --json` output parses as JSON with exactly the
  two FR2 keys; a unit test asserts the shape and that `version`
  matches `CARGO_PKG_VERSION`.
- **AC3** Unit test covers the `unknown` fallback path of the SHA
  provider function (the pure formatting/shape logic is testable
  without invoking git).
- **AC4** Workspace DoD green: `cargo fmt --check`, `cargo clippy
  --workspace --all-targets -- -D warnings`, `cargo test --workspace`
  from `crates/`.

## 5. Out of scope

Version reporting for other crates, `--version` flag changes on
existing subcommands, embedding build timestamps (non-reproducible), or
any evidence-envelope change.
