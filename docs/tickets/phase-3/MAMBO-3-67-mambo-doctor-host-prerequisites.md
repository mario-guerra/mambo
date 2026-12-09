# MAMBO-3-67 — mambo doctor: host prerequisite checks and a working quickstart

**Sprint:** 3 · **Priority:** P1 · **Effort:** S ·
**Status:** MERGED (`8c08a87`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** none.

**Spec basis:** `crates/README.md` pinned scanner procedure (SALSA-3-02
admission guard); defect flagged during MAMBO-3-64 landing (2026-12-08):
the published quickstart dead-ends at first publish on a fresh host.

---

## 1. Why — the advertised golden path fails at its last step

The quickstart in `README.md` (and mirrored on the website) walks a new
operator through compose-up, ticket lint, plan, approve, and execute —
all of which work on a fresh machine — and then fails closed at
`mambo publish --target local` because the admission guard requires
pinned gitleaks and cargo-deny binaries that nothing in the quickstart
installs or even mentions. The install procedure lives only in
`crates/README.md`. A second, older gap: the quickstart never says how
to obtain the `mambo` binary itself (no build step between `git clone`
and `mambo ticket lint`). The failure mode is safe but the first-contact
experience contradicts the published path, and nothing on the host
reports what is missing or how to fix it.

## 2. Required change

1. A `mambo doctor` subcommand that checks every host prerequisite and
   prints one line per check — pass or fail — with the exact fix
   command on failure. Checks, each implemented fail-soft (a missing
   item is a reported finding, never a panic or early exit):
   - Docker daemon reachable; the `infra/compose` stack's containers
     running (Restate, Postgres) and Postgres accepting connections on
     the compose port.
   - `infra/compose/.env` present (with a pointer to `.env.example`
     when absent).
   - gitleaks and cargo-deny resolvable per the production resolution
     order in `crates/gh/src/scan.rs` (`MAMBO_GITLEAKS_BIN` /
     `MAMBO_CARGO_DENY_BIN`, then `PATH`), reporting found path and
     version, failing when the version differs from the pinned one in
     `crates/README.md`.
   - Java runtime presence, reported as an **optional** check (needed
     only for `make tla`), never affecting the exit code.
2. `mambo doctor` exits non-zero when any required check fails, zero
   when all required checks pass; output is deterministic in check
   order and plain language (no bare acronyms per the MAMBO-3-59
   glossary direction).
3. A `scripts/setup-scanners.sh` that performs the `crates/README.md`
   pinned install end to end on macOS arm64 and Linux x64: download,
   SHA-256 verify against the digests in `crates/README.md`, extract to
   `~/.mambo-scanners/`, print the export lines (or the PATH
   instruction) for the two binaries. Checksum mismatch aborts without
   installing anything.
4. Quickstart corrections, same content in both places:
   - `README.md` golden-path block gains a build step for the `mambo`
     binary and a `./scripts/setup-scanners.sh` + `mambo doctor` line
     before first publish.
   - The website quickstart (`site/app/page.jsx`, `GOLDEN_PATH_TEXT`
     constant and the rendered block) is updated to match. Site changes
     are committed on a site-repo branch, not in the factory commit;
     the factory commit must not move the submodule pointer.

## 3. Acceptance criteria

1. [ ] On a host with the stack up and scanners installed,
   `mambo doctor` prints all required checks as passing and exits 0.
2. [ ] With `MAMBO_GITLEAKS_BIN` pointed at a nonexistent path and the
   binary absent from `PATH`, `mambo doctor` reports the gitleaks check
   as failing, names `scripts/setup-scanners.sh` as the fix, exits
   non-zero, and still reports every other check (no early exit).
3. [ ] A version-mismatch double (any executable printing a wrong
   version string) makes the corresponding scanner check fail with the
   found-vs-pinned versions in the message — covered by a unit or
   integration test using a stub binary, not a live download.
4. [ ] `scripts/setup-scanners.sh` on a clean `~/.mambo-scanners/`
   installs both scanners with verified checksums, after which
   `mambo doctor`'s scanner checks pass; a corrupted download (wrong
   checksum) aborts with no files installed.
5. [ ] The README quickstart, run top to bottom on a host with Docker
   and Rust only, reaches a successful `mambo publish --target local`
   with no steps outside the block.
6. [ ] The Java check is reported as optional and a missing Java does
   not affect the exit code.
7. [ ] Full DoD green.

## 4. Out of scope

- Installing Docker, Rust, or Java on the operator's behalf.
- Any change to the admission guard's fail-closed behavior or the
  pinned scanner versions.
- Windows support for `scripts/setup-scanners.sh`.
- Auto-remediation in `mambo doctor` (it reports and prescribes; it
  does not install).

## 5. Permitted new dependencies

None. (Version probing shells out to the scanner binaries exactly as
`crates/gh/src/scan.rs` already does.)

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green,
plus a manual `mambo doctor` transcript on the development host (both
a failing and a passing run) pasted into the lane report.

## 7. Commit

Exactly one factory commit: `MAMBO-3-67: mambo doctor host checks,
scanner setup script, working quickstart`. Site changes as one commit
on a site-repo branch. No trailers.
