# T1 verified facts — WP1 workspace, lockfile, and lease-token environment

**Ticket:** MAMBO-40175-01-F1 (crate scaffold, config, gateway client, WP1 facts)
**Scope of this WP1 record:** workspace manifest, `crates/Cargo.lock` delta,
verified lease-token env var, import blast radius, and `.lockedfiles` check.
All facts below were read from the working tree at this commit; no fact is
assumed.

## 1. Workspace manifest facts (`crates/Cargo.toml`)

- `resolver = "3"` (`crates/Cargo.toml:29`, inside `[workspace]`).
- `edition = "2024"` in `[workspace.package]` (`crates/Cargo.toml:33`).
- `[workspace.lints.rust] unsafe_code = "forbid"` (`crates/Cargo.toml:36-37`).
- `mambo-agent` is registered in `members`; the crate itself declares
  `publish = false`, `version.workspace = true`, `edition.workspace = true`,
  `license.workspace = true`, and `[lints] workspace = true`, with no
  `unsafe` code in `crates/mambo-agent/src/**`.
- Dependencies used are all already locked in `crates/Cargo.lock`:
  `clap` (`4.6.8`, derive), `reqwest` (`0.12.28`, `json` + `rustls-tls`),
  `serde` (`1.0.229`, derive), `serde_json` (`1.0.154`), and `tokio`
  (`1.54.1`). No new external package was added.

## 2. Exact `crates/Cargo.lock` diff

```diff
diff --git a/crates/Cargo.lock b/crates/Cargo.lock
index 3ea161b2..b80e37cd 100644
--- a/crates/Cargo.lock
+++ b/crates/Cargo.lock
@@ -1868,6 +1868,17 @@ version = "0.1.3"
 source = "registry+https://github.com/rust-lang/crates.io-index"
 checksum = "4050469837a6ff301cd14c1f8f24f88549e6d548f24f64e2148eb0f72cebc51f"
 
+[[package]]
+name = "mambo-agent"
+version = "0.1.0"
+dependencies = [
+ "clap",
+ "reqwest 0.12.28",
+ "serde",
+ "serde_json",
+ "tokio",
+]
+
 [[package]]
 name = "mambo-cli"
 version = "0.1.0"
```

`LOCK_DIFF_CONFINED: true`

Why true: the delta consists solely of the single local `mambo-agent`
package entry plus its dependency list; no external-package entry, version,
source, checksum, or dependency edge changed. (The workspace member list
lives in `crates/Cargo.toml`, not `crates/Cargo.lock`.) Per R-7 / E-1, a
`true` result unblocks the `mambo-agent` work in later slices; a `false`
result would halt the later work in-source.

## 3. Verified lease-token environment variable

The exact stage-runner lease-token env var is **`MAMBO_STAGE_TOKEN`**, frozen
as `mambo_agent::config::LEASE_TOKEN_ENV`.

`file:line` citations:

- `crates/model-gateway/src/wire_profile.rs:109` defines
  `pub const TOKEN_ENV: &str = "MAMBO_STAGE_TOKEN";` (the single source of the
  name used by the Codex adapter).
- `crates/stage-runner/src/adapters.rs:124` (inside
  `facade_environment`, lines 118–133) injects the bearer token under
  `wire_profile::TOKEN_ENV`; the comment at lines 113–116 states this is the
  only place the token travels.
- `crates/stage-runner/src/execution.rs:1445` builds the Codex agent
  environment by calling `facade_environment(&lease.token, &identity)`;
  `execution.rs` carries no literal env name itself and delegates to
  `adapters.rs`.
- `crates/stage-runner/src/adapters.rs:1100` asserts the injected key is
  `MAMBO_STAGE_TOKEN` with the fixture token value.
- Supporting identity env names verified in the same reads:
  `crates/model-gateway/src/wire_profile.rs:113` (`MAMBO_REQUEST_ID`), `:114`
  (`MAMBO_STAGE_ID`), `:115` (`MAMBO_STAGE_NAME`); header names at `:116`
  (`x-mambo-request-id`), `:117` (`x-mambo-stage-id`), `:118`
  (`x-mambo-stage-name`).

`mambo_agent::config::LEASE_TOKEN_ENV` is `"MAMBO_STAGE_TOKEN"` and
`config::Cli::resolve_with` reads the token from that exact key; the unit
test `lease_token_is_read_from_the_verified_stage_runner_env_var` fails if
the key changes.

## 4. Import blast radius check

Command executed from the repository root:

```
grep -rn "mambo_agent\|mambo-agent" --include=*.rs --include=*.toml crates \
  | grep -v "^crates/mambo-agent/"
```

Result: only `crates/Cargo.toml:25: "mambo-agent",` (the workspace member
registration). **No existing crate imports `mambo_agent`.** No consumer of
the new library exists outside `crates/mambo-agent/**` at this commit.

## 5. `.lockedfiles` check

Changed paths checked against every non-comment glob in `.lockedfiles`:
`crates/Cargo.toml`, `crates/Cargo.lock`, `crates/mambo-agent/Cargo.toml`,
`crates/mambo-agent/src/{lib,config,gateway,error,main}.rs`,
`crates/mambo-agent/tests/cli.rs`, and this file. Result: **no path matches
any `.lockedfiles` glob**.

## 6. Budget-stop mapping amendment owner

The budget-stop mapping in `crates/mambo-agent/src/gateway.rs` is the
pre-audit heuristic: HTTP `402`, JSON `error.code`/`code` equal to
`budget_stop`/`budget_exhausted`/`budget_exceeded`, or top-level
`budget_stop: true` map to `budget_stop`; all other non-2xx responses map to
`protocol`. **T3 is the amendment owner** for the verified model-gateway
facade response shape and must amend this mapping (and commit the matching
test fixture) immediately after its facade audit; the heuristic must not ship
unamended to the sandbox. The code comment at the mapping in `gateway.rs`
names T3 as the amendment owner.
