# SALSA-2-09 exit report — Plane A sandbox (pinned image, egress proxy, workspace lifecycle)

Branch: `build/salsa-2-09`. One commit, subject
`SALSA-2-09: plane A sandbox (pinned image, egress proxy, workspace lifecycle)`.

## What shipped

- `infra/plane-a/` — `Dockerfile.sandbox` (base `rust@sha256:6258907a…`,
  Codex CLI `rust-v0.171.0` fetched per-arch and verified by SHA-256,
  non-root `sandbox` uid 10001), `squid-policy.conf.tmpl` (default-deny
  per-stage policy with immutable `{request_id, stage_id, stage_name}`
  attribution in every log line), `docker-compose.yml` (loopback-only
  local OCI registry on `127.0.0.1:5010` + shared egress network +
  `x-plane-a` conformance block), `build.sh` (local-registry digest
  workflow), `smoke.sh` (N6 proof), `README.md`.
- `config/plane-a.toml` — `version = "plane-a.v1"`, digest-pinned
  sandbox and proxy image references, per-stage-name domain allowlists
  (`code`, `fix`, `review`, `test`), fail-closed loader semantics.
- `crates/sandbox` — zero-dependency crate (workspace-locked `toml`
  only; all container/git interaction via `std::process::Command`):
  `load_config`/`allowlist_for` (fail-closed), `provision_workspace`
  (clean clone at pinned ref, reuse rejected), `launch` (per-stage
  `internal: true` network + per-stage squid proxy whose rendered,
  natively validated policy carries only that stage's allowlist;
  explicit env only; non-root enforced), `wait` (completion/timeout;
  timeout kills and fully cleans up via the handle-local serialized
  cleanup owner), `destroy(&SandboxHandle)` (non-consuming, repeatable,
  loud on residue).
- `docs/enterprise-gap-ledger.md` row 23 (N7): v1 egress allowlists
  live in versioned plane config keyed by stage name because frozen
  stage-contract.v0 has no egress field; enterprise path is a
  contract-carried egress declaration feeding the same proxy mechanism.

## Pinned image provenance

Local-registry workflow (`build.sh`): build → push to
`127.0.0.1:5010` → parse registry-reported manifest digest → remove
transient tag → pull back **by digest** (daemon retains only the
immutable reference; registry stopped afterwards). Resulting pinned
reference, recorded in `config/plane-a.toml` and re-verified by
`build.sh` on every run:

```
127.0.0.1:5010/salsa/plane-a-sandbox@sha256:268b1094c82cf204fcb27b51a208a3c21f06b38b8cd462dc175e17d662e367c0
```

No floating tags exist anywhere in the tree; the `:local-build` tag is
transient inside `build.sh` and deleted before the digest pull.

## DoD results

From `crates/`, without Docker:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — 176 passed, 0 failed (sandbox crate: 55
  unit tests; live test `plane_a_isolation_conformance` is `#[ignore]`).

From `contracts/tests` (untouched): `npm ci && npm test` —
71 passed + 5 consistency checks, 0 failed.

Operator-run live validations (local Docker daemon):

- `infra/plane-a/build.sh` — digest agreement OK against
  `config/plane-a.toml`.
- `infra/plane-a/smoke.sh` — PASS (full output below).
- `cargo test -p sandbox --test plane_a_live -- --ignored` — 1 passed
  (same four N6 checks plus destroy idempotency and the live timeout
  path, via the public crate API).

## smoke.sh output (verbatim)

```
=== check 0: config/compose/image agreement + non-root user ===
OK: digest agreement verified; image user=sandbox
=== provisioning stage resources (smoke-1795207619-stage-a) ===
OK: stage policy rendered and natively validated
OK: stage container up, effective uid=10001 (non-root)
=== check 1: direct egress (no proxy env) must FAIL ===
OK: direct connection failed as required
=== check 2: allowlisted domain through the proxy must return 200 ===
OK: https://github.com returned 200 through the stage proxy
=== check 3: non-allowlisted domain must be DENIED and logged ===
OK: denial observed with exact stage attribution:
    ts=1795207623.040 request_id=smoke-1795207619 stage_id=stage-a stage_name=code dst=example.com verdict=TCP_DENIED status=403
=== check 4: destroy removes every stage resource ===
OK: container, proxy, network, proxy state, and workspace are gone

SMOKE PASS: all Plane A isolation checks succeeded (smoke-1795207619-stage-a)
```

## Proxy selection gate (N5)

Squid (`ubuntu/squid@sha256:6a097f68…`, upstream 6.6) passed the gate:
mature and widely deployed, `dstdomain` host allowlisting for both
plain HTTP and HTTPS `CONNECT`, native config validation
(`squid -k parse`, run against every rendered per-stage policy before
the proxy starts), and a structured `logformat` carrying the static
`{request_id, stage_id, stage_name}` attribution. No custom or
unpinned software was required; no escalation needed.

## Notes / limitations

- The sandbox image build is not byte-reproducible across cache
  flushes (apt/codex download layers); the digest is pinned once and
  `build.sh` fails closed on any divergence.
- Stage vocabulary (`code`, `fix`, `review`, `test`) follows
  SALSA-2-02; planning stages never reach Plane A. The in-process
  model gateway is reached as `host.docker.internal` through the
  stage proxy (documented in `config/plane-a.toml`).
- Docker 29 containerd-store subtlety: removing an image's last tag
  also drops a coexisting digest reference, so `build.sh` removes the
  transient tag **before** the digest pull (regression-proofed with an
  explicit post-pull inspect).
