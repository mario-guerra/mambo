# SF-1-01: Scaffold the Rust workspace and CI

**Sprint:** 1 · **Priority:** P0 · **Effort:** S · **Status:** Ready

## 1. Overview

Create the `crates/` Cargo workspace that every later ticket builds inside,
with formatting, linting, and test wiring that enforces the uniform
Definition of Done mechanically.

## 2. Technical

Spec: reference-architecture §4 (component table names the crates),
ADR-0002 (Rust control plane).

- Workspace root `crates/Cargo.toml` with members: `contracts`, `intake`,
  `policy`, `orchestration`, `stage-runner`, `model-gateway`, `gh`,
  `evidence`, `solo-cli`. Each is a library crate except `solo-cli` (binary,
  name `solo`). Every crate compiles with a placeholder module and one
  passing smoke test — no logic.
- `rust-toolchain.toml` pinning current stable (channel + components
  `rustfmt`, `clippy`).
- Workspace-level lints: `[workspace.lints.rust] unsafe_code = "forbid"`,
  clippy pedantic off (default clippy only, `-D warnings` comes from CI).
- `.github/workflows/rust.yml` is a **locked path** — instead add the CI
  commands to a `crates/justfile` or `crates/Makefile` (`fmt`, `clippy`,
  `test` targets) that a future locked-file CI change can call. Do not
  touch `.github/workflows/*`.
- Root `README.md` already names `crates/` — do not edit it.

## 3. Validation

- `cargo build --workspace`, `cargo test --workspace`, `cargo fmt --check`,
  `cargo clippy --workspace --all-targets -- -D warnings` all green from
  `crates/`.

## 4. Acceptance criteria

- [ ] Nine member crates build; `solo` binary runs and prints version.
- [ ] Toolchain pinned via `rust-toolchain.toml`.
- [ ] `unsafe_code = "forbid"` at workspace level.
- [ ] Make/just targets for fmt, clippy, test exist and pass.
- [ ] No file matching a `.lockedfiles` glob was touched.

## 5. Dependencies

- Blocks: every other SF-1 ticket. Blocked by: none.

## 6. Cross-boundary impact

None — pure scaffold, no contracts consumed.

## 7. Permitted new dependencies

None beyond the standard library (dev-dependencies for smoke tests also
none). `clap` arrives with SF-1-09, not here — `solo` may hard-code its
version string.

## 8. Out of scope

Any real logic; any dependency; Docker; CI YAML (locked); editing the
component responsibilities (they come from ref-arch §4, T3).
