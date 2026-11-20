# SALSA-2-09: Plane A sandbox — pinned image, egress proxy, workspace lifecycle

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (97e06d7, 2026-11-20; smoke independently verified)
**Dispatch mode:** factory planning run (not direct).

## 1. Overview

D2 (ratified): Phase 2 implements Plane A only — ephemeral Linux
containers from a pinned image, egress only via an allowlisting forward
proxy (ADR-0005). Today no plane exists: planning stages run in-process
in the orchestration service, and nothing can execute an agent inside an
isolated workspace. SALSA-2-10 builds the stage-runner execution mode
(agent-in-workspace, git-bundle export) and SALSA-2-11 the execution
workflow; both need a substrate to stand on. This ticket builds that
substrate and nothing above it:

1. **Pinned sandbox image** — one Linux image containing the toolchain
   and headless CLI agent runtime (ADR-0003), referenced by digest from
   versioned config. No `latest` tags anywhere.
2. **Egress control** — stage containers attach to an internal Docker
   network with no direct route out; the sole egress path is an HTTP(S)
   forward-proxy container enforcing a per-stage domain allowlist.
   Docker provides no built-in egress allowlisting — the proxy *is* the
   mechanism (ADR-0005), and denials are observable events.
3. **Workspace lifecycle** — Rust primitives to provision a per-stage
   workspace (repo checkout snapshot at the request's pinned ref),
   launch the sandbox container against it, and destroy it after
   artifact extraction. No persistent state survives a stage.

Deliberately NOT here: agent dispatch into the sandbox, skill
materialization, artifact/git-bundle export, verdict parsing — all
SALSA-2-10. This ticket's product is infrastructure plus a small crate
API that 2-10 consumes.

## 2. Technical

### Verified facts (sources read 2026-11-20)

- ADR-0005 (locked): Plane A stage containers sit on an internal Docker
  network; only egress is the forward proxy with per-stage domain
  allowlist; proxy denials are logged as policy events; workspace
  destroyed after artifact extraction; image pinned.
- `contracts/schemas/stage-contract.v0.schema.json` (frozen) has **no
  egress/domain-allowlist field** — `tool_allowlist` is MCP tool
  mounting (ADR-0008), not network policy. ADR-0005's phrase "registries
  named by the stage contract" is not expressible in v0.
- `infra/` contains only `compose/` (control-plane stack). The glob
  `infra/plane-b/*` is locked; `infra/plane-a/` does not exist and is
  NOT locked.
- `config/` holds versioned policy files (`routing.v2.toml` pattern:
  explicit `version` key, validated loader, fail-closed parsing).
- `crates/stage-runner` runs planning stages via gateway invocations;
  it has no container or sandbox awareness. `run_subprocess` (tokio
  `Command`) is the existing subprocess pattern.
- The execution-stage contracts (SALSA-2-02) declare
  `execution_plane: linux-container` resolution by the scheduler; the
  sandbox must be addressable per stage with
  `{request_id, stage_id}`-scoped naming for evidence attribution.

### Normative requirements

**N1 — `infra/plane-a/` tree.** New directory (unlocked) holding:
- `Dockerfile.sandbox` — the pinned stage image: a digest-pinned base
  (`FROM <image>@sha256:…`, never a floating tag), non-root stage user,
  git + the Rust toolchain matching `crates/rust-toolchain.toml`, and
  the headless CLI agent runtime per ADR-0003. Every apt/toolchain
  input version-pinned to the extent the ecosystem allows.
- Egress proxy configuration and compose wiring: an internal network
  (`internal: true`) for stage containers, the proxy container
  dual-homed (internal + egress-capable network), nothing else on the
  internal network routable outward. Proxy choice is the plan's
  decision; it must be a boring, widely deployed forward proxy capable
  of domain allowlisting and structured denial logging.
- `smoke.sh` — operator-runnable proof of the isolation claims (N6).

**N2 — Allowlist source is versioned config, not the contract.**
`config/plane-a.toml` with explicit `version` key: image reference
(name@digest), proxy settings, and per-stage-name domain allowlists
(stage names from the stage-contract vocabulary; unknown stage name at
lookup = fail closed, no default-allow list). Baseline allowlists for
the execution stages: model gateway host, `github.com`,
`crates.io`/`static.crates.io`/`index.crates.io` — exact set is the
plan's decision, minimal by default. Rationale recorded in the file:
the frozen stage-contract.v0 cannot carry an egress field; moving the
allowlist into a future stage-contract version is a gap-ledger entry
(N7). Model-name literals do not appear here (image digests and domains
are not model names, but routing model identifiers must not leak in).

**N3 — Sandbox crate.** New workspace crate `crates/sandbox` exposing a
minimal API for 2-10 (exact signatures are the plan's decision; the
capabilities are normative):
- load + validate `config/plane-a.toml` (fail-closed on missing/invalid
  fields, unknown version, or unpinned image reference);
- `provision_workspace`: materialize a clean checkout of the target
  repo at the request's pinned ref into a per-stage directory named by
  `{request_id, stage_id}` (reject reuse of an existing directory);
- `launch`: start the sandbox container from the pinned image with the
  workspace bind-mounted, attached ONLY to the internal network, proxy
  env (`HTTP_PROXY`/`HTTPS_PROXY`/`NO_PROXY`) set, no credentials in
  the environment beyond what the caller passes explicitly, labeled
  with `{request_id, stage_id}` for attribution, wall-time bounded
  (kill on expiry);
- `destroy`: remove container and workspace; idempotent; a failed
  destroy is loud, never silent;
- container interaction via the `docker` CLI as a subprocess (zero new
  Rust dependencies; consistent with the existing subprocess pattern).
  Docker-unavailable is a typed, fail-closed error.

**N4 — No persistent state.** Nothing a stage writes survives outside
its workspace directory, and the workspace is destroyed by `destroy`.
No named volumes, no host mounts beyond the per-stage workspace, no
`--privileged`, no docker-socket mount into the sandbox.

**N5 — Denial observability.** Proxy denials must be inspectable per
stage: the proxy's structured log (mapped to the host or a compose
volume readable by the operator) must record destination host and
verdict, and `smoke.sh` must demonstrate retrieving the denial lines
for a known-blocked request. (Wiring denials into the evidence envelope
is 2-10/2-11 territory — observability here, attribution there.)

**N6 — Conformance proof (`smoke.sh` + ignored Rust integration test).**
Both must prove, against a locally built image:
1. a container on the internal network with no proxy env CANNOT reach
   an external host (connect fails);
2. the same container CAN fetch an allowlisted domain through the
   proxy (HTTP 200);
3. a non-allowlisted domain through the proxy is DENIED (proxy error
   status) and the denial appears in the proxy log;
4. after `destroy`, the workspace directory and container are gone.
The Rust test follows the existing ignored/live-stack convention
(`#[ignore]`, run explicitly by the operator or dev-stack CI target);
`cargo test --workspace` stays green without Docker.

**N7 — Gap-ledger entry.** Append one row to
`docs/enterprise-gap-ledger.md` (not locked): v1 egress allowlists live
in versioned plane config keyed by stage name because stage-contract.v0
is frozen without an egress field; the enterprise path is a
contract-carried egress declaration in a future stage-contract version,
consumed by the same proxy mechanism.

### Out of scope

- Agent dispatch, skill materialization into the workspace, artifact or
  git-bundle extraction, verdict parsing (SALSA-2-10).
- Execution workflow wiring and evidence-envelope recording of denials
  (SALSA-2-11).
- Plane B anything (`infra/plane-b/*` is locked; deferred per D2).
- Scheduler/plane-selection logic; registry push of the image (local
  build only in Phase 2).
- Changes to any frozen contract or locked file.

## 3. Acceptance criteria

1. `infra/plane-a/` exists with the pinned `Dockerfile.sandbox`,
   proxy + internal-network compose wiring, and `smoke.sh`; the image
   builds locally; no floating tags anywhere in the tree.
2. `config/plane-a.toml` exists with version key, digest-pinned image
   reference, and per-stage-name allowlists; the `crates/sandbox`
   loader rejects missing fields, unknown versions, unpinned images,
   and unknown stage names at lookup (fail-closed, tested).
3. `crates/sandbox` provides provision/launch/destroy with the N3/N4
   properties; unit tests cover config validation, naming, reuse
   rejection, and destroy idempotency without requiring Docker.
4. The N6 conformance proof exists: `smoke.sh` passes against a local
   Docker daemon (operator-run; output pasted into the exit report),
   and the ignored Rust integration test encodes the same four checks.
5. No locked file touched; no model-name literal outside `config/`;
   zero new Rust dependencies; gap-ledger row appended (N7).
6. DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`
   (Docker not required); `npm test` from `contracts/tests` unchanged
   and green.

## 4. Dependencies

None (parallel-safe: new `infra/plane-a/`, new crate, new config file;
touches no file another in-flight ticket edits).

## 5. Permitted new dependencies

None. Container interaction is `docker` CLI subprocess; the proxy is a
container image pinned by digest in `infra/plane-a/`, not a Rust
dependency.

## 6. Validation

Planning run: `plan-ticket.sh run docs/tickets/phase-2/SALSA-2-09-plane-a-sandbox.md`
(default $5 budget). Builder DoD per acceptance criterion 6, plus
operator-run `smoke.sh` whose output lands in the exit report at
`docs/reports/phase-2/`.
