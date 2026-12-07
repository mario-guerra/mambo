# MAMBO workspace — operator notes

## Publish-admission scanner toolchain (SALSA-3-02)

`mambo publish` runs two fail-closed admission guards on the host that
executes it (`crates/gh/src/scan.rs`): a secret scan (gitleaks) over the
added/modified files of the publication delta and a dependency-advisory
scan (cargo-deny) whenever the delta touches `Cargo.toml`/`Cargo.lock`
state. **Publication refuses if any scanner binary, policy file, or the
pinned advisory database is missing, the wrong version, or fails to run.**
Install the toolchain below on every host that publishes.

### Pinned versions

| Tool | Version | Verification |
| --- | --- | --- |
| gitleaks | 8.30.1 | release-artifact sha256 (below) + `gitleaks version` checked at admission |
| cargo-deny | 0.18.9 | release-artifact sha256 (below) + `cargo-deny --version` checked at admission |
| RustSec advisory-db | commit `ea5dfbd1213db9152043a034f2838f9cbf7a2585` | `git rev-parse HEAD` checked at admission; consumed with `--disable-fetch` |

Release-artifact sha256 digests:

| Artifact | sha256 |
| --- | --- |
| `gitleaks_8.30.1_linux_x64.tar.gz` | `551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb` |
| `gitleaks_8.30.1_darwin_arm64.tar.gz` | `b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5` |
| `cargo-deny-0.18.9-x86_64-unknown-linux-musl.tar.gz` | `491d04e4c05d7c92582e3d40ec94126c52472a546326a6d29473a5a4e73babd2` |
| `cargo-deny-0.18.9-aarch64-apple-darwin.tar.gz` | `a06e6cbab3d51f51997c5bb986580e4127b65ac323d2f354535bcca0a5d9b67f` |

The same pins are enforced in code (`crates/gh/src/scan.rs` constants) and
in CI (`.github/workflows/rust-ci.yml` `gitleaks`, `cargo-deny`, and
`admission-scanners` jobs). Changing a pin means changing both places in
one commit.

### Install (macOS arm64 example)

```sh
# gitleaks 8.30.1
curl -fsSL -o gitleaks.tar.gz \
  https://github.com/gitleaks/gitleaks/releases/download/v8.30.1/gitleaks_8.30.1_darwin_arm64.tar.gz
echo "b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5  gitleaks.tar.gz" | shasum -a 256 -c
mkdir -p ~/.mambo-scanners/gitleaks-8.30.1
tar -xzf gitleaks.tar.gz -C ~/.mambo-scanners/gitleaks-8.30.1 gitleaks

# cargo-deny 0.18.9
curl -fsSL -o cargo-deny.tar.gz \
  https://github.com/EmbarkStudios/cargo-deny/releases/download/0.18.9/cargo-deny-0.18.9-aarch64-apple-darwin.tar.gz
echo "a06e6cbab3d51f51997c5bb986580e4127b65ac323d2f354535bcca0a5d9b67f  cargo-deny.tar.gz" | shasum -a 256 -c
mkdir -p ~/.mambo-scanners
tar -xzf cargo-deny.tar.gz -C ~/.mambo-scanners
```

On Linux x86_64 use the `linux_x64` / `x86_64-unknown-linux-musl` artifacts
and the digests above. (`cargo install cargo-deny --version 0.18.9 --locked`
is an acceptable alternative source for cargo-deny.) Put both binaries on
`PATH`, or point the guards at them explicitly with `MAMBO_GITLEAKS_BIN`
and `MAMBO_CARGO_DENY_BIN`. Never commit binaries to the repository.

### Advisory database (deterministic, no vendored snapshot)

The advisory database is **not** vendored into this repository. It is
provisioned at install time as a git clone pinned to an exact commit, and
the admission guard verifies that identity (`git rev-parse HEAD`) before
every use, then runs cargo-deny with `--disable-fetch` so results are
deterministic for the pin:

```sh
db="${CARGO_HOME:-$HOME/.cargo}/advisory-dbs/advisory-db-3157b0e258782691"
mkdir -p "$(dirname "$db")"
git clone https://github.com/RustSec/advisory-db "$db"
git -C "$db" checkout --detach ea5dfbd1213db9152043a034f2838f9cbf7a2585
git -C "$db" rev-parse HEAD   # must print ea5dfbd1213db9152043a034f2838f9cbf7a2585
```

The directory name `advisory-db-3157b0e258782691` is the cargo-deny 0.18.9
clone-path derivation for the canonical advisory-db URL; keep it exactly.

**Refresh owner: the operator.** Refreshing means: pick a new advisory-db
commit, update `ADVISORY_DB_COMMIT` in `crates/gh/src/scan.rs` and in
`.github/workflows/rust-ci.yml`, update this README, re-run
`cargo deny check` from `crates/`, resolve any newly reported advisories
(fix or documented ignore in `deny.toml`), and re-provision the clone on
every publishing host. The pin should be refreshed at least once per
sprint.

### Policy files

* `.gitleaks.toml` (repo root) — gitleaks ruleset; extends the built-in
  default rules with narrow, documented allowlists for synthetic test
  fixtures.
* `deny.toml` (repo root) — cargo-deny policy: advisories (with documented
  ignores), license allow-list, bans, and crates.io-only sources.

Both files are required at admission; a missing policy file refuses
publication.

### Validating an install

```sh
cd crates
cargo test -p gh --test scanners -- --ignored
```

All five gated integration tests must pass; they exercise the real pinned
tools, including a seeded synthetic-secret refusal and a known-advisory
(RUSTSEC-2020-0071) refusal.

Note: a full-tree `gitleaks dir .` scan must run against a clean checkout.
Compiled artifacts under `crates/target/` embed PEM header strings from
the pkcs crates and trip the `private-key` rule; they are deliberately
**not** allowlisted (an allowlisted directory name would become a hiding
place at publish admission). CI always scans a fresh checkout; locally,
scan a fresh clone or ignore findings under `crates/target/`.

## Database-backed tests (disposable-database convention, E3-06)

The dev stack's `factory` database is production state — the evidence
chain, spend ledger, and publication records — never a test fixture.
E3-06 documents a suite that treated it as one and broke the next
`mambo migrate`. The following is normative for every DB-backed test
suite in this workspace:

* DB-backed test suites **MUST** use the disposable-database harness:
  provision a uniquely named scratch database per test from
  `MAMBO_TEST_ADMIN_DATABASE_URL` (owner `factory_migrate`), apply the
  crate's own migration SQL to that scratch database through
  `MAMBO_TEST_MIGRATE_DATABASE_URL`, exercise it through
  `MAMBO_TEST_WRITER_DATABASE_URL`, then drop it and assert zero
  residue (`pg_database` absence check). Reference implementations:
  `crates/gh/tests/credential_store.rs`,
  `crates/model-gateway/tests/ledger_postgres.rs` (the latter adds the
  factory guard, panic-safe cleanup, and the residue assertion).
* Tests **MUST NOT** connect to, or run DDL against, any database
  named `factory`. Harnesses **MUST** reject a `factory` target before
  opening a connection (see `ensure_not_factory` in
  `ledger_postgres.rs`, with ungated regression coverage).
* `mambo migrate` is the **only** migration path for real databases.
  Applying migration SQL directly (`include_str!`) is permitted solely
  against a harness-provisioned scratch database.
* Suites **MUST** stay `#[ignore]`d with the marker
  `requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)` and
  activate only via explicit environment plus `-- --ignored`.

Activation example (throwaway server with the factory role topology —
placeholder credentials, never the live stack):

```sh
cd crates
MAMBO_TEST_ADMIN_DATABASE_URL=postgres://postgres:CHANGEME@127.0.0.1:15999/postgres \
MAMBO_TEST_MIGRATE_DATABASE_URL=postgres://factory_migrate:CHANGEME@127.0.0.1:15999/postgres \
MAMBO_TEST_WRITER_DATABASE_URL=postgres://factory_writer:CHANGEME@127.0.0.1:15999/postgres \
cargo test -p model-gateway --test ledger_postgres -- --ignored
```
