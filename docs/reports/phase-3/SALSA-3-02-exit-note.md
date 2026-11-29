# SALSA-3-02 exit note

Secret and dependency scanning: CI + publish admission (audit rows 1.9,
1.13; W0-2).

## T1 implementation map (SALSA-3-02-T1)

Source-verified before implementation began:

- **Shared admission extension point:** `crates/gh/src/publish.rs`,
  inside `publish_with_token`, immediately after
  `admission::evaluate(pinned_base, &base_files, tree)` — after the
  read-only fetch of the pinned base and `remote_tree_files`, before
  materialization, commit, push, or any GitHub API mutation. The scanner
  guards are wired as `scan::evaluate(context.scanners, &base_files,
  tree)` at exactly that point, so execution order is: deterministic
  SALSA-3-05 diff guards → secret guard → dependency guard → first
  mutation.
- **Target branch point:** only the `github` target exists today
  (SALSA-3-08 `local` not yet built). The guards sit at the shared
  admission layer that precedes all target-specific behavior, so a local
  publisher reusing `publish_with_token`'s admission path inherits them;
  local/github parity is structural, not yet end-to-end proven (see
  Limitations).
- **Tree types:** `archive::ValidatedTree` / `archive::TreeFile`
  (canonical UTF-8 `/`-separated paths, `FileMode::{Regular,Executable}`,
  full content bytes). Symlinks and non-UTF-8 paths are refused upstream
  at archive validation; renames appear as delete+add, so the renamed
  content is scanned as an added file. Deletions carry no content and are
  not secret-scanned, but Cargo manifest/lockfile deletions do trigger
  the dependency guard against the surviving workspace lineage.
- **Subprocess policy:** the existing publication path (`gitwork.rs`)
  uses plain blocking `std::process::Command` with no timeout. The
  scanner guards do NOT inherit that: every scanner subprocess runs under
  a bounded 300 s timeout (`scan::run_bounded`); expiry kills the child
  and refuses publication. This satisfies the gated plan's bounded-
  timeout requirement without touching the SALSA-3-05 framework.
- **Refusal channel:** `PublishError::Admission(String)` — the same
  channel the SALSA-3-05 guards use. Messages carry repository-relative
  path + rule id (secret guard) or Cargo root + advisory-check status
  (dependency guard). Matched secret content is never parsed, logged,
  or propagated: gitleaks runs `--redact`, stdout/stderr discarded, the
  JSON report is read for `File`/`RuleID` only and written to a
  guard-private temporary directory whose destruction is itself
  fail-closed.
- **Admission runtime:** the host running `salsa publish`
  (operator-managed environment; no container image). Provisioning is an
  operator install procedure — see `crates/README.md`.
- **Scanner/advisory refresh owner:** the operator (procedure in
  `crates/README.md`).
- **Cargo topology resolution:** `scan::resolve_cargo_roots` parses the
  result tree's `Cargo.toml` files (`toml` crate, already a gh
  dependency) to map touched manifests/lockfiles to their nearest
  enclosing workspace root; orphan lockfiles or malformed manifests
  refuse. cargo-deny then runs once per deduplicated root against the
  fully materialized result tree.
- **Frozen contracts:** no change to `contracts/**` was required; safe
  diagnostics fit the existing `PublishError::Admission` string channel.

## T3 authorization record (workflow modification)

Amendment A1 in `docs/tickets/phase-3/README.md` grants this ticket (and
only this ticket plus SALSA-3-01) modification of `.github/workflows/*`.
Approved surface used: extension of `.github/workflows/rust-ci.yml`
(three new jobs: `gitleaks`, `cargo-deny`, `admission-scanners`). No new
workflow file was added. This citation is the recorded T3 approval
required by the gated plan.

## Pinned tools and provenance

| Tool | Pin | Verification |
| --- | --- | --- |
| gitleaks | 8.30.1 | release sha256 `551f6fc8…70eb` (linux_x64), `b40ab0ae…b6a5` (darwin_arm64); `gitleaks version` re-verified at every admission |
| cargo-deny | 0.18.9 | release sha256 `491d04e4…abd2` (x86_64-musl), `a06e6cba…9b67f` (darwin_arm64); `cargo-deny --version` re-verified at every admission |
| RustSec advisory-db | commit `ea5dfbd1213db9152043a034f2838f9cbf7a2585` | `git rev-parse HEAD` verified before every advisory check; consumed with `--disable-fetch` |

Pins are enforced in code (`crates/gh/src/scan.rs` constants) and
duplicated in `.github/workflows/rust-ci.yml`; `config/` is not a
writable surface for this ticket, so the workflow duplication is the
accepted parity cost (a pin refresh must change both in one commit —
documented in `crates/README.md`).

### Advisory-database determinism (architect ruling)

No vendored snapshot is committed. Mechanism: digest-pinned git commit
of <https://github.com/RustSec/advisory-db>, provisioned at install time
(CI step / operator procedure) at
`$CARGO_HOME/advisory-dbs/advisory-db-3157b0e258782691`, identity-
verified (`git rev-parse HEAD` must equal the pin) before use, and
checked with network fetching disabled (`--disable-fetch`, which itself
errors fail-closed if the database is absent). Refresh owner: operator;
procedure in `crates/README.md`. The directory name is cargo-deny
0.18.9's URL-derived clone path, verified empirically on macOS and
asserted by the CI jobs on Linux.

## Committed policy and documented allowances

### `deny.toml` (honest-start policy)

- **advisories**: five documented ignores required by the current frozen
  `Cargo.lock` (no fix available or no safe upgrade inside this ticket's
  scope): RUSTSEC-2023-0071 (`rsa`, Marvin timing sidechannel — no fixed
  release exists), RUSTSEC-2026-0387, RUSTSEC-2026-0543 (`chrono`
  unmaintained), RUSTSEC-2026-0592 (`url`), RUSTSEC-2026-0620
  (`curve25519-dalek`). Each carries an inline reason; removal is part
  of the operator's advisory-refresh duty.
- **licenses**: explicit allow-list of the 12 licenses present in the
  tree (Apache-2.0, BSD-1/2/3-Clause, BSL-1.0, CDLA-Permissive-2.0,
  ISC, MIT, MIT-0, Unicode-3.0, Unlicense, Zlib).
- **bans**: `multiple-versions = "warn"`, `wildcards = "deny"` with
  `allow-wildcard-paths = true` (workspace path-deps). This required
  `publish = false` on all 15 workspace crates — a factual no-op (none
  are published) that makes the wildcard ban enforceable.
  `Cargo.lock` is unchanged.
- **sources**: crates.io only; unknown registries/git denied.

### `.gitleaks.toml` (default ruleset + narrow allowlists)

Extends the gitleaks 8.30.1 default rules. Three narrow, documented
allowlists for pre-existing synthetic fixtures (rule- and
target-scoped, not directory-scoped): the `idempotency_key`
contracts-test literal, the codex capture-fixture `prompt_cache_key`
UUID, and the deliberate TEST-ONLY RSA key in
`crates/gh/tests/http_api.rs` (path-scoped to that one file).
Residual risk, recorded honestly: these allowlists also apply at
admission, so those exact patterns/paths would be admitted in a
published tree. Compiled artifacts under `crates/target/` are
deliberately NOT allowlisted (that directory name would become an
admission hiding place); full-tree scans must run on clean checkouts
(note in `crates/README.md`).

## Fail-closed behavior (AC3)

Proven by unit tests (`crates/gh/src/scan.rs`, 16 tests, fake-tool
doubles) and real-tool integration tests
(`crates/gh/tests/scanners.rs`, 5 tests, `#[ignore]`-gated on the
pinned toolchain): missing binary, wrong tool version, missing
`.gitleaks.toml`/`deny.toml`, missing or identity-mismatched advisory
database, spawn failure, hung subprocess (bounded timeout kill),
unreadable/malformed report, scanner error exit, and scratch-cleanup
failure all refuse publication. There is no silent-skip path; the only
no-scan outcome is an empty publication delta. `salsa publish` resolves
`ScannerConfig` fail-closed before any publication work begins.

## Acceptance criteria status

1. **CI jobs green + seeded-secret red run (AC1): pending operator
   push.** Jobs implemented and validated locally (YAML parses; pinned
   artifacts, layouts, and checksums verified; clean-checkout gitleaks
   scan exits 0; full `cargo deny check` green; gated admission tests
   green). Builders never push — operator procedure below.
2. **Admission tests (AC2): met.** Seeded synthetic secret refuses
   naming `path [rule github-pat]` with content redacted (asserted);
   RUSTSEC-2020-0071 fixture (`time = 0.1.45`) refuses; clean trees and
   clean Cargo deltas admit; unchanged base files are outside the delta.
3. **Fail-closed availability (AC3): met** (see above).
4. **Remediation rows 1.9 / 1.13 flipped (AC4): met**, same commit,
   evidence filled, run URLs marked pending operator push.
5. **DoD green from `crates/` (AC5): met** — `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace` all green locally.

## Operator procedure for AC1 evidence (builders never push)

1. Push `build/salsa-3-02` and open a **draft PR**; record the run URLs
   of the green `gitleaks`, `cargo-deny`, and `admission-scanners` jobs.
2. From the ticket branch, create a scratch branch
   (e.g. `scratch/salsa-3-02-gitleaks-red`), add one file containing an
   obviously synthetic GitHub-PAT-shaped token (e.g. the
   `ghp_FAKE…`-prefixed fixture from `crates/gh/tests/scanners.rs`,
   assembled, with a `FAKE` marker), push, open a draft PR, and record
   the **red** `gitleaks` run URL.
3. Delete the scratch branch and close its PR immediately after
   capture. The scratch branch exists only operator-side; it is not in
   this commit.
4. Append the three run URLs to this exit note (or the remediation
   evidence column) in a follow-up operator commit.

Run URLs: **pending operator push** (all three).

## Limitations (honest-claims)

- Non-Rust dependency ecosystems are out of scope (W0; ticket §2.4).
- `local`/`github` guard parity is structural: both route through the
  shared admission seam, but the `local` target (SALSA-3-08) does not
  exist yet, so no end-to-end local proof is possible.
- The gitleaks allowlists for synthetic fixtures apply at admission as
  well as in CI (narrow, rule/path-scoped; documented above).
- The advisory-db clone directory name is cargo-deny-version-specific
  and was derived empirically on macOS; the CI jobs assert it on Linux
  on first operator push.
- CI run-URL evidence awaits operator push (procedure above).
- The DB-gated publication e2e tests (`crates/gh/tests/publication.rs`)
  now additionally require the pinned gitleaks on the host that runs
  them (documented in the test header).
