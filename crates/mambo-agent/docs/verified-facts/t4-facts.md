# T4 verified facts — Plane A offline build path, lease-token transport, and T3 budget-stop shape

**Ticket:** MAMBO-40175-04-FACTSGATE (Plane A offline build-path facts gate)
**Base commit:** `610c691eedeacbcaca99a65a2ca429dc38b0c0ba`
**Scope of this record:** the facts the T4 sandbox-image integration consumes,
each with exact `file:line` citations read from the working tree at the base
commit: the existing `Dockerfile.sandbox` stages, the Claude and Codex install
lines, the Rust toolchain layers, the `build.sh` build context, the Cargo
manifests/workspace membership, prebaked-dependency-layer and vendored-copy
availability, the verified lease-token env var and HTTP request transport
(including plain-HTTP acceptance), and the exact T3 budget-stop response shape
used by the merged `model-gateway`/`mambo-agent` implementation. No fact below
is assumed, and no image-build success is claimed.

**Locked-file check:** the deliverable path
(`crates/mambo-agent/docs/verified-facts/t4-facts.md`) does not match any
non-comment glob in `.lockedfiles` (`.lockedfiles:1-18`).

## Gate values

```text
offline_build_path: prebaked-dependency-layer
build_path_available: true
decision: PROCEED
lease_token_transport: env MAMBO_STAGE_TOKEN -> Authorization: Bearer <token> HTTP request header on POST {MAMBO_GATEWAY_BASE_URL}/v1/chat/completions; plain HTTP accepted
budget_stop_shape: HTTP 429 Too Many Requests; Content-Type: text/plain; charset=utf-8; body "budget enforcement stopped invocation: <BudgetStop Debug>"
commands_run: see section 8
limitations: see section 9
```

| Key | Value |
| --- | --- |
| `offline_build_path` | `prebaked-dependency-layer` |
| `build_path_available` | `true` |
| `decision` | `PROCEED` |
| `lease_token_transport` | env `MAMBO_STAGE_TOKEN` -> `Authorization: Bearer <token>` HTTP request header on `POST {MAMBO_GATEWAY_BASE_URL}/v1/chat/completions`; plain HTTP accepted |
| `budget_stop_shape` | HTTP `429 Too Many Requests`, `Content-Type: text/plain; charset=utf-8`, body `budget enforcement stopped invocation: <BudgetStop Debug>` |
| `commands_run` | recorded in §8 |
| `limitations` | recorded in §9 |

The gate is `PROCEED` because the prebaked-dependency-layer path exists in the
current `infra/plane-a/Dockerfile.sandbox` and is driven by
`infra/plane-a/build.sh` (see §§4-5). The vendored-copy path is **not**
available (§5), but it is not needed while the prebaked layer remains the
selected path.

## 1. Dockerfile stages and build context

The current `infra/plane-a/Dockerfile.sandbox` has **one build stage** (a single
`FROM`, no `AS` name, no multi-stage build yet); adding the required
multi-stage `mambo-agent` build is downstream T4 work, not present at this
base commit.

| Fact | Location |
| --- | --- |
| Single `FROM` stage, digest-pinned `rust:1.100.0-bookworm` base | `infra/plane-a/Dockerfile.sandbox:20` |
| Stage ARG `TARGETARCH` | `infra/plane-a/Dockerfile.sandbox:22` |
| Non-root stage user `sandbox` (`useradd`, then `USER sandbox`) | `infra/plane-a/Dockerfile.sandbox:378-381` |
| Container workdir `/workspace` | `infra/plane-a/Dockerfile.sandbox:382` |
| Container idle command | `infra/plane-a/Dockerfile.sandbox:384-387` |
| Build context directory is `infra/plane-a` (`SCRIPT_DIR`, the final `docker build` argument) | `infra/plane-a/build.sh:38-39, 143` |
| Staged `rust-toolchain.toml` copied from the build context | `infra/plane-a/Dockerfile.sandbox:103`; staged by `infra/plane-a/build.sh:75` |
| Staged `dep-skeleton` copied from the build context | `infra/plane-a/Dockerfile.sandbox:317`; staged by `infra/plane-a/build.sh:85-132` |

Consequence for T4: the build context is `infra/plane-a/`, so any new
`crates/mambo-agent` source staged for the image build must be copied into
`infra/plane-a/` by `build.sh` before `docker build` (the existing pattern is
`infra/plane-a/build.sh:75` for `rust-toolchain.toml` and `infra/plane-a/build.sh:85-132` for
`dep-skeleton`). At this base commit `build.sh` stages only `rust-toolchain.toml`
and `dep-skeleton`; it does not yet stage `crates/mambo-agent`.

## 2. Existing Claude and Codex install lines

Both existing agent runtimes are installed as checksum-pinned standalone
binaries in the single stage; neither is removed or modified by this ticket.

| Fact | Location |
| --- | --- |
| Codex runtime pin (`CODEX_RELEASE`, per-arch SHA-256 arg block) | `infra/plane-a/Dockerfile.sandbox:22-31` |
| Codex download + SHA-256 verification + install to `/usr/local/bin/codex` | `infra/plane-a/Dockerfile.sandbox:33-54` |
| `codex-code-mode-host` companion download + hash verification + install | `infra/plane-a/Dockerfile.sandbox:46-54` |
| Codex existing-version probe | `infra/plane-a/Dockerfile.sandbox:53`; also `:85` |
| Claude runtime pin (`CLAUDE_VERSION`, per-arch SHA-256 arg block) | `infra/plane-a/Dockerfile.sandbox:56-70` |
| Claude download + SHA-256 verification + install to `/usr/local/bin/claude` | `infra/plane-a/Dockerfile.sandbox:71-85` |
| Claude existing-version probe with telemetry/update kill switches | `infra/plane-a/Dockerfile.sandbox:82-84` |
| Both binaries retained side by side | `infra/plane-a/Dockerfile.sandbox:44, 53, 80-85` |

## 3. Rust toolchain layers

| Fact | Location |
| --- | --- |
| Repository Rust toolchain pin `channel = "1.100.0"` with `rustfmt`/`clippy` | `crates/rust-toolchain.toml:1-3` |
| Build-context copy of the repo toolchain pin | `infra/plane-a/Dockerfile.sandbox:103`; staged by `infra/plane-a/build.sh:75, 90` |
| `rustup component add rustfmt clippy` layer | `infra/plane-a/Dockerfile.sandbox:104-118` (component add at `:105`) |
| Resolved toolchain pinned + `stable-<triple>` symlink created | `infra/plane-a/Dockerfile.sandbox:106-108` |
| Login-shell PATH/toolchain profile `/etc/profile.d/50-mambo-rust.sh` | `infra/plane-a/Dockerfile.sandbox:109-111` |
| Shell-free toolchain probes (`cargo fmt`, `cargo clippy`, `cargo --version`) | `infra/plane-a/Dockerfile.sandbox:112-118` |
| Cargo build parallelism cap (`CARGO_BUILD_JOBS=4`) | `infra/plane-a/Dockerfile.sandbox:126` |
| `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=0` | `infra/plane-a/Dockerfile.sandbox:134-135` |
| Prebaked target dir `CARGO_TARGET_DIR=/opt/mambo/cargo-target` | `infra/plane-a/Dockerfile.sandbox:316` |

## 4. Cargo manifests, workspace, and lockfile

| Fact | Location |
| --- | --- |
| Workspace root manifest and `members = [` list | `crates/Cargo.toml:1-2` |
| Workspace members (25 members; `mambo-agent` is a member at line 25) | `crates/Cargo.toml:3-27`; `crates/Cargo.toml:25` |
| Workspace resolver 3 | `crates/Cargo.toml:29` |
| Workspace package metadata and lints (`unsafe_code = "forbid"`) | `crates/Cargo.toml:31-37` |
| Dev profile (`debug = "line-tables-only"`) | `crates/Cargo.toml:39-44` |
| `mambo-agent` package manifest (`name = "mambo-agent"`, workspace-inherited version/edition/license) | `crates/mambo-agent/Cargo.toml:1-6` |
| `mambo-agent` dependency set (`clap`, `globset`, `regex`, `reqwest`, `serde`, `serde_json`, `tokio`) | `crates/mambo-agent/Cargo.toml:8-15` |
| `mambo-agent` workspace lints inheritance | `crates/mambo-agent/Cargo.toml:17-18` |
| Lockfile format and package count (445 `[[package]]` entries; SHA-256 `bcf5b958e506cd21d2627aa5f148997364d20c21d216ec000ec874106cf7c599`) | `crates/Cargo.lock:1-3`; hash from `sha256sum` recorded in §8 |
| `mambo-agent` locked dependency entry (all dependencies already in `Cargo.lock`) | `crates/Cargo.lock:1871-1882` |
| `crates/Cargo.toml` SHA-256 `89234907a5d37f94c1610fd66ac186c52920d370e2c25aeced0ef0f915973fd9` | hash from `sha256sum` recorded in §8 |
| `mambo-agent --version` support (clap `version` declaration) | `crates/mambo-agent/src/config.rs:47-51` |

No new dependency is required: every `mambo-agent` dependency is already
present in the committed lockfile (`crates/Cargo.lock:1871-1882`).

## 5. Offline build-path availability

### 5.1 Prebaked-dependency-layer: AVAILABLE (`prebaked-dependency-layer`)

The repository already ships the SALSA-3-29 prebaked dependency layer in the
sandbox image and its staging script:

| Fact | Location |
| --- | --- |
| Prebaked-layer design block (lockfile-keyed, dev profile, fixed in-image target dir) | `infra/plane-a/Dockerfile.sandbox:292-315` |
| `ENV CARGO_TARGET_DIR=/opt/mambo/cargo-target` (image-level, reaches shell-free exec) | `infra/plane-a/Dockerfile.sandbox:316` |
| `COPY dep-skeleton /tmp/dep-skeleton` | `infra/plane-a/Dockerfile.sandbox:317` |
| Dependency-graph bake `cargo build --workspace --all-targets --locked` | `infra/plane-a/Dockerfile.sandbox:322` |
| Stub-artifact cleanup for workspace members (so real sources compile fresh) | `infra/plane-a/Dockerfile.sandbox:330-343` |
| Registry cache/sources retained in `CARGO_HOME` with write permissions | `infra/plane-a/Dockerfile.sandbox:313-315, 344-345` |
| Prebaked-layer exec-path probes | `infra/plane-a/Dockerfile.sandbox:346-351` |
| `build.sh` stages the lockfile plus every workspace member's `Cargo.toml` and stub sources | `infra/plane-a/build.sh:78-132` |
| `build.sh` stages `crates/Cargo.toml`, `crates/Cargo.lock`, `crates/rust-toolchain.toml` | `infra/plane-a/build.sh:88-90` |
| `build.sh` derives the member list from `crates/Cargo.toml` | `infra/plane-a/build.sh:131` |
| `build.sh` prints the staged lockfile SHA-256 for audit | `infra/plane-a/build.sh:134-141` |
| `build.sh` builds `Dockerfile.sandbox` with context `infra/plane-a` | `infra/plane-a/build.sh:143` |

Because `mambo-agent` is a workspace member (`crates/Cargo.toml:25`), its
manifest is staged into the dependency skeleton by `infra/plane-a/build.sh:92-131`, and its
locked dependencies (`crates/Cargo.lock:1871-1882`) are part of the graph baked
by `infra/plane-a/Dockerfile.sandbox:322`. The layer is therefore available for the T4
multi-stage build to reuse; adding the `mambo-agent` binary does not require a
new offline dependency mechanism. The current Dockerfile does **not** yet have
the multi-stage build or the `RUN /usr/local/bin/mambo-agent --version` line;
those remain downstream T4 integration work.

### 5.2 Vendored-copy path: UNAVAILABLE

No vendored crate copy exists at the base commit:

| Fact | Evidence |
| --- | --- |
| No tracked `vendor/` directory or cargo source-replacement config (`vendor/**`, `.cargo/config*`) | `git ls-files | grep -E '(^|/)vendor(/|$)|\.cargo/config'` returned no paths |
| No working-tree `vendor/` or `crates/vendor/` directory | `ls -d vendor crates/vendor` returned none |
| No `.cargo/config.toml` in the working tree | `find . -path ./.git -prune -o -name 'config.toml' -path '*cargo*' -print` returned no paths |
| Workspace manifest has no `[source]` replacement or `[patch]` section | `crates/Cargo.toml:1-44` |

The vendored-copy path is therefore unavailable, but unnecessary while the
prebaked-dependency-layer path in §5.1 is available.

## 6. Verified lease-token env var and HTTP request transport

| Fact | Location |
| --- | --- |
| `mambo-agent` lease-token env var constant `LEASE_TOKEN_ENV = "MAMBO_STAGE_TOKEN"` | `crates/mambo-agent/src/config.rs:16-22` |
| `model-gateway` / `stage-runner` canonical token env constant `TOKEN_ENV = "MAMBO_STAGE_TOKEN"` | `crates/model-gateway/src/wire_profile.rs:108-109` |
| `mambo-agent` gateway base-URL env var `MAMBO_GATEWAY_BASE_URL` | `crates/mambo-agent/src/config.rs:23-24` |
| Stage-runner adapter builds the env map with `MAMBO_GATEWAY_BASE_URL`, `MAMBO_STAGE_TOKEN`, `MAMBO_MODEL`, and the three identity envs | `crates/stage-runner/src/adapters.rs:310-352` (token env at `:331-334`; base URL at `:326-330`) |
| Adapter strips the Codex-shaped `/v1` suffix from `MAMBO_GATEWAY_BASE_URL` (the agent appends `/v1/chat/completions`) | `crates/stage-runner/src/adapters.rs:314-330` |
| Token is read from the environment only, never argv | `crates/mambo-agent/src/config.rs:87-113`; `crates/stage-runner/src/adapters.rs:354-394` |
| HTTP request transport: `Authorization: Bearer <lease token>` request header | `crates/mambo-agent/src/gateway.rs:56-67, 95-112` |
| Request target: `POST {gateway_base_url}/v1/chat/completions` | `crates/mambo-agent/src/gateway.rs:18-19, 69-72, 85-121` |
| Request also carries `Content-Type: application/json` and the three stage identity headers | `crates/mambo-agent/src/gateway.rs:98-111` |
| Gateway facade extracts `Authorization: Bearer <token>` and rejects missing/empty token with 401 | `crates/model-gateway/src/facade.rs:881-890` |
| Gateway facade verifies the token by constant-time SHA-256 digest comparison; unknown/revoked = 401 | `crates/model-gateway/src/facade.rs:891-907` |
| Gateway facade enforces the three identity headers (exactly one each, equal to registration) | `crates/model-gateway/src/facade.rs:909-947` |
| HTTP client construction: one `reqwest::Client`, redirects disabled, proxies disabled, total timeout | `crates/mambo-agent/src/gateway.rs:40-54` |

**Plain HTTP acceptance: YES.** `MAMBO_GATEWAY_BASE_URL` is validated to accept
the `http` and `https` schemes (`crates/mambo-agent/src/config.rs:275-285`), the
`GatewayClient` builder sets no `https_only` restriction
(`crates/mambo-agent/src/gateway.rs:43-54`), and the client's own loopback
tests drive plain `http://127.0.0.1:<port>` endpoints
(`crates/mambo-agent/src/gateway.rs:326-349, 445-464`). This matches the Plane A
in-container gateway reachability model (`host.docker.internal` plain HTTP to
the per-stage facade port).

## 7. Verified T3 budget-stop response shape (merged implementation)

The merged T3 implementation (MAMBO-40175-03-F2) emits budget stops as a plain
HTTP response (not JSON):

| Fact | Location |
| --- | --- |
| `BudgetStop` enum variants (terminal variant name is rendered in the body) | `crates/model-gateway/src/budget.rs:12-27` |
| `BUDGET_STOP_STATUS = 429` (`429 Too Many Requests`) | `crates/model-gateway/src/handler.rs:36-37` |
| `BUDGET_STOP_CONTENT_TYPE = "text/plain; charset=utf-8"` | `crates/model-gateway/src/handler.rs:39-40` |
| `BUDGET_STOP_BODY_PREFIX = "budget enforcement stopped invocation: "` | `crates/model-gateway/src/handler.rs:42-45` |
| Body construction `format!("{BUDGET_STOP_BODY_PREFIX}{stop:?}")` | `crates/model-gateway/src/handler.rs:54-59` |
| Full response emitter (429 + content-type header + body) | `crates/model-gateway/src/handler.rs:61-71` |
| `/v1/chat/completions` budget-stop branch records `registration.budget_stop` and calls the shared emitter | `crates/model-gateway/src/facade.rs:1032-1043` |
| `/v1/responses` and `/v1/messages` use the same shared budget-stop response | `crates/model-gateway/src/facade.rs:625-633, 844-852` |
| Agent-side verified mapping: HTTP 429 + body prefix + non-empty variant | `crates/mambo-agent/src/budget_stop.rs:16-33` |
| Agent gateway maps the verified shape to `AgentErrorCode::BudgetStop` (other non-2xx -> `Protocol`) | `crates/mambo-agent/src/gateway.rs:132-143` |
| Committed shared fixture pinning the exact shape | `crates/mambo-agent/tests/fixtures/budget-stop.json:1-5` (`{"status":429,"content_type":"text/plain; charset=utf-8","body":"budget enforcement stopped invocation: TurnCapExceeded"}`) |
| Gateway emitter test asserts the fixture against the real emitter | `crates/model-gateway/src/handler.rs:80-110` |
| Agent mapper process test asserts `error{code:"budget_stop"}` and non-zero exit | `crates/mambo-agent/tests/budget_stop_mapping.rs:293-321` |

**Exact verified response:** HTTP status `429 Too Many Requests`,
`Content-Type: text/plain; charset=utf-8`, body
`budget enforcement stopped invocation: <BudgetStop Debug>` (for example
`budget enforcement stopped invocation: TurnCapExceeded`). It is **not** JSON
and does **not** carry an `error.code` field; the body prefix is the
machine-checkable discriminator that the agent maps to
`error{code:"budget_stop"}` (`crates/mambo-agent/src/budget_stop.rs:22-33`).

## 8. Commands run

| Command | Observed result |
| --- | --- |
| `git rev-parse HEAD` | `610c691eedeacbcaca99a65a2ca429dc38b0c0ba` |
| `grep -n '^FROM' infra/plane-a/Dockerfile.sandbox` | one stage: `20:FROM docker.io/library/rust@sha256:75d26c23...` |
| `sha256sum crates/Cargo.lock crates/Cargo.toml` | `bcf5b958e506cd21d2627aa5f148997364d20c21d216ec000ec874106cf7c599  crates/Cargo.lock`; `89234907a5d37f94c1610fd66ac186c52920d370e2c25aeced0ef0f915973fd9  crates/Cargo.toml` |
| `grep -c '^\[\[package\]\]' crates/Cargo.lock` | `445` |
| `grep -n '"mambo-agent"' crates/Cargo.toml` | `25:    "mambo-agent",` |
| `cd crates && cargo metadata --offline --locked --no-deps --format-version 1` | exit 0; 25 workspace packages; `mambo-agent` present |
| `git ls-files \| grep -E '(^\|/)vendor(/\|$)\|\.cargo/config'` | no matching paths (vendored copy absent) |
| `ls -d vendor crates/vendor` | no such directories (vendored copy absent) |
| `find . -path ./.git -prune -o -name 'config.toml' -path '*cargo*' -print` | no matching paths (no `.cargo/config.toml`) |
| `command -v docker` | no `docker` binary in this stage sandbox |
| `cargo --version` | `cargo 1.100.0 (3acc79c0c 2026-11-05)` |
| `cd crates && cargo fmt --check --all` | exit 0 |
| `cd crates && cargo clippy --workspace --all-targets --offline -- -D warnings` | exit 0; `Finished dev profile [unoptimized] target(s) in 34.72s` |
| `cd crates && cargo test --workspace --offline` | exit 0; 148 result blocks `test result: ok`, 0 failures |

## 9. Limitations

- **No image build was executed in this stage.** This sandbox has no `docker`
  binary (`command -v docker` returned nothing), so no `docker build` or
  `infra/plane-a/build.sh` run is claimed. This report records static
  `file:line` facts from the committed tree plus an offline Cargo metadata
  check; it does **not** claim image-build success. The live buildability proof
  remains the downstream build-stage `RUN /usr/local/bin/mambo-agent --version`
  line, which does not exist at this base commit.
- **The current Dockerfile is single-stage.** The multi-stage `mambo-agent`
  build and the `build.sh` staging of `crates/mambo-agent` into the
  `infra/plane-a` build context are required downstream work; neither is
  present at the base commit.
- **The vendored-copy path is unavailable.** There is no tracked or
  working-tree `vendor/` tree and no cargo source-replacement config at the base
  commit. The prebaked-dependency-layer path is the available offline path.
- **The prebaked layer is dev-profile and lockfile-keyed.** Reusing it for the
  new binary assumes the committed `crates/Cargo.lock` stays unchanged; a
  lockfile change would recompile the delta into the container's copy-on-write
  layer (`infra/plane-a/Dockerfile.sandbox:310-315`).
- **No lease token value is recorded here.** Only the env var name, the
  `Authorization: Bearer <token>` transport, and the verified response shape
  are recorded; the token itself is never printed, committed, or placed in
  `argv`.

## 10. Decision

`decision: PROCEED` because `build_path_available: true` and
`offline_build_path: prebaked-dependency-layer` are supported by the existing
prebaked dependency layer at `infra/plane-a/Dockerfile.sandbox:292-351` and
its staging in `infra/plane-a/build.sh:78-132`. This record makes no
buildability claim beyond those cited facts.
