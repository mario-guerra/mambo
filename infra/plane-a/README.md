# Plane A — Linux-container execution plane substrate (SALSA-2-09)

Implements ADR-0005's Plane A mechanics: a digest-pinned sandbox image, an
allowlisting forward proxy as the sole egress path, and per-stage isolation
topology. Consumed by `crates/sandbox`; agent dispatch and artifact export
are SALSA-2-10.

## Files

| File | Purpose |
|---|---|
| `Dockerfile.sandbox` | Pinned stage image: digest-pinned `rust:1.95-bookworm` base (git + stable Rust toolchain per `crates/rust-toolchain.toml`), checksum-pinned Codex CLI agent runtime (ADR-0003), non-root `sandbox` user. |
| `docker-compose.yml` | Loopback-only local OCI registry (build-time digest assignment) + the shared `mambo-plane-a-egress` network. The `x-plane-a` block is cross-checked against `config/plane-a.toml` by `crates/sandbox` before any Docker resource starts. |
| `squid-policy.conf.tmpl` | Native squid policy template; `crates/sandbox` renders one fresh policy per stage from the stage's allowlist + immutable `{request_id, stage_id, stage_name}` and validates it with `squid -k parse` before proxy startup. |
| `build.sh` | Builds the sandbox image, pushes to the local registry, resolves the registry manifest digest, pulls back by digest, removes the transient tag, verifies agreement with `config/plane-a.toml`. |
| `smoke.sh` | Operator-run proof of the four N6 isolation claims against the local daemon. |

## Runtime topology (created per stage by `crates/sandbox`)

```text
workspace bind mount ── stage container ──[internal: true net]── stage proxy ──[mambo-plane-a-egress]── allowlisted hosts only
```

- Each stage gets its own `internal: true` Docker network; only that
  stage's proxy is dual-homed. Stage containers never join the egress
  network and cannot reach another stage's proxy.
- Proxy denials are structured log lines (per-stage host-mounted
  `mambo-access.log`) carrying `request_id`, `stage_id`, `stage_name`,
  destination host, timestamp, and `verdict=TCP_DENIED`.
- Nothing persists: no named volumes, no privileged mode, no docker-socket
  mounts; `destroy` removes container, proxy, network, generated proxy
  state, and workspace.

## Operator workflow

```sh
infra/plane-a/build.sh    # build + pin; compares digest with config/plane-a.toml
infra/plane-a/smoke.sh    # N6 isolation proof (output goes in the exit report)

# crate-level live conformance test (same four checks via the Rust API):
cd crates && cargo test -p sandbox --test plane_a_live -- --ignored
```

Mutable runtime state (rendered policies, proxy logs, smoke workspaces)
lives under the `denial_log_root` configured in `config/plane-a.toml`
(default `.tmp/plane-a/`, which is gitignored). Never commit it.
