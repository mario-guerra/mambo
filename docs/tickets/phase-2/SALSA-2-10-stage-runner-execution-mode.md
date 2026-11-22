# SALSA-2-10 — Stage runner execution mode: agent-in-workspace, git-bundle export

**Sprint:** 2 · **Priority:** P0 · **Effort:** L · **Status:** MERGED (9b08da9; reviewed, DoD green)

**Depends on:** SALSA-2-02 (execution stage contracts, merged), SALSA-2-03
(CAS artifact store, merged), SALSA-2-09 (Plane A sandbox, merged).

**Spec basis:** defect 5 resolution ("patches never travel through the
model gateway; the agent runs inside the sandboxed workspace and the stage
exports the resulting commits as a `git bundle` artifact into the CAS") and
defect 4 resolution (digest-after-verify) in
`docs/architecture/execution-loop-defect-resolutions.md`; ADR-0003
(subprocess skills / headless agent runtime); ADR-0005 (Plane A isolation);
the four merged execution stage contracts in `contracts/stages/`.

## Problem

The factory can plan work but cannot execute it. The planning loop drives
the model gateway **in-process** and writes documents; execution stages
(`code`, `review`, `fix`, `test`) instead require an agent editing files
inside a Plane A sandbox, with the resulting change set transported as git
history — a fundamentally different runner mode that does not exist yet.
Three verified gaps:

1. **No model path into the sandbox.** `config/plane-a.toml` allowlists
   `host.docker.internal` precisely so stage agents can reach the model
   gateway through the stage proxy — but `crates/model-gateway` exposes
   only an in-process API (`Gateway::start_session`); nothing listens on
   any port. A sandboxed agent today has no governed way to call a model.
2. **No execution runner.** `crates/stage-runner` runs planning stages
   (prompt in, document out). Nothing provisions a workspace, launches the
   sandbox, drives an agent to completion, or enforces the execution
   contracts' budgets and verdict specs.
3. **No patch transport.** Nothing exports workspace commits as a
   `patch.v1` bundle into the CAS, so execution output cannot be
   referenced by digest in evidence.

## Normative requirements

**N1 — Gateway HTTP facade (loopback-only, attribution-preserving).**
A facade that makes the existing in-process gateway reachable from inside
a stage sandbox, with these properties:
- Binds **only** to a loopback interface on the Docker host (reachable
  from containers as `host.docker.internal`; never on a routable
  interface). Port configurable; a sensible pinned default.
- Speaks an OpenAI-compatible chat-completions wire shape sufficient for
  the pinned agent runtime (Codex CLI `rust-v0.171.0`, already installed
  in the sandbox image by SALSA-2-09) configured with a custom provider
  `base_url`.
- Every request **must** carry the stage identity (`request_id`,
  `stage_id`, frozen `stage_name`) and a per-launch bearer token minted by
  the runner and injected via the sandbox's `explicit_environment` (the
  only sanctioned env channel, per SALSA-2-09). Requests missing or
  mismatching identity or token are rejected — fail closed.
- **Token lifetime = the stage-registration window.** The token is
  registered with the facade before `sandbox::launch` and revoked at
  `destroy` (including timeout cleanup). A multi-turn agent **reuses the
  same token across all its requests** — that is normal operation, not
  replay. The replay boundary is registration: any request presenting a
  token that is not currently registered (never minted, or already
  revoked) fails closed. No per-request nonce or signing protocol at n=1;
  per-request credentials are an enterprise gap-ledger candidate.
- **Credential-lifetime scope ruling (E-SALSA-2-10-05, resolved).** The
  request envelope's `authority.max_credential_ttl_seconds` bound is
  scoped by the frozen schema's own field description to **provider
  platform credentials** (GitHub installation tokens, revoked via
  `DELETE /installation/token`, per ADR-0004). The facade bearer token is
  an internal session-binding secret for a loopback service — it is not a
  minted platform credential and that bound **does not apply to it**.
  There is NO token rotation protocol: the token lives exactly the
  registration window (which may span the contract's full wall-time
  budget) and is revoked on every terminal path (normal completion,
  timeout, failure, crash cleanup). Plans must not derive a 300-second
  facade-token limit from the request fixture.
- **Session ownership ruling (E-SALSA-2-10-03 adjunct, resolved).**
  Registering a token creates and owns **exactly one** admitted
  `GatewaySession` for that stage; every facade request bearing the token
  is routed through that session (serialized), preserving cumulative
  spend and turn accounting across the multi-turn stage. `Gateway::invoke`
  (fresh-session-per-call) must not be used by the facade.
- **Reachability ruling (E-SALSA-2-10-03, resolved).** The supported
  mechanism is **Docker Desktop host-loopback forwarding**: on Docker
  Desktop (macOS — the factory's Plane A host platform, as exercised live
  by SALSA-2-09's smoke test), container connections to
  `host.docker.internal` are forwarded by the Desktop VM's host relay and
  are accepted by listeners bound to `127.0.0.1`. Proof obligations:
  (a) a unit/integration assertion that the facade listener's bound
  `local_addr` is a loopback address (constructive proof that no routable
  interface accepts connections), and (b) the live conformance test (N7)
  proving the container → proxy → `host.docker.internal` → facade path
  end-to-end. On a platform without this forwarding the facade is simply
  unreachable — fail-closed, attributed in proxy logs; Linux-host
  portability (gateway-IP binding + compensating controls) is a
  **gap-ledger row**, not in scope.
- The facade **delegates** to `model_gateway::Gateway` — routing (by
  frozen stage name against `config/routing.v2.toml`, fail-closed, no
  tier fallback), budgets, price cards, attribution rows, and span events
  all apply unchanged. The facade must be structurally incapable of
  bypassing attribution: no code path invokes a provider except through
  the existing gateway.
- Facade lifetime is bounded by the stage run (started by the runner
  before `launch`, stopped after `destroy`), or process-wide with
  per-stage token registration — planning run decides, with
  crash-cleanup consequences argued either way.

**N2 — Agent-in-workspace execution for probabilistic stages.**
For contracts with `kind: probabilistic` (`code`, `review`, `fix`):
- Provision the workspace at the pinned ref via
  `sandbox::provision_workspace`, launch via `sandbox::launch` with the
  stage identity and a wall-time timeout taken from the contract's
  `budgets.wall_time_seconds`.
- **Workspace materialization rule.** `provision_workspace` yields a clean
  checkout of the pinned **base** ref; that is the correct starting tree
  only for `code`. For every stage that takes a `patch.v1` input
  (`review`, `fix`, `test`), the runner **must materialize the patch
  before the stage starts**: fetch the bundle bytes from the CAS by
  digest, `git bundle verify` against the provisioned checkout, fetch the
  bundle into it, and check out the bundle's head commit. The runner then
  asserts (a) the bundle's prerequisite (base) commit equals the pinned
  base ref and (b) post-checkout `HEAD` equals the bundle head — any
  mismatch is a fail-before-invocation tooling failure; the stage agent
  never starts against a wrong tree. `fix` produces its new commits on
  top of the materialized patch head, and its exported bundle range is
  pinned-base → new `HEAD` (superseding patch, not a delta-of-delta).
- Drive the agent runtime (Codex CLI, headless/non-interactive mode)
  inside the stage container via `docker exec`, supplied with: the skill
  content named by the contract's `skill_ref` (hash-verified against the
  contract before use), the ticket artifact, and the stage inputs named by
  the contract's `inputs`.
- The agent edits files and commits in the workspace git. For `code` and
  `fix` the runner verifies the workspace `HEAD` advanced past the pinned
  ref; a stage that produced no commit is a substantive failure, not an
  empty success.
- `review` judges the tree already present in the workspace and must not
  need write access to produce its verdict; its network allowlist is
  gateway-only (already enforced by the merged `config/plane-a.toml`).

**N3 — Patch transport and output artifacts (defect 5, defect 4).**
- Export the commits the stage added (pinned ref → final `HEAD`) as a
  `git bundle`, stored in the CAS as the contract's `patch.v1` output;
  `fix` additionally emits `patch-diff.v1` (textual diff of the same
  range); `review` emits `review.v1` and `review-findings.v1` with a
  structured go/hold verdict conforming to its `verdict_spec`.
- **Quiescence-then-export ordering (E-SALSA-2-10-02, resolved).** The
  lifecycle is `… → wait → quiesce → export/digest → destroy`. Add an
  **additive** sandbox lifecycle operation `quiesce` that stops and
  removes the stage's workload container, proxy container, and network
  while **retaining the workspace directory**; its postcondition is that
  no container of this stage exists (verified by inspect-absence), so no
  workload process can mutate the workspace. The runner then exports
  bundles/diffs/reports from the host-side workspace path, computes
  digests, and persists to CAS; the digest recorded is the digest of the
  bytes actually stored. Only then does the existing `destroy` run
  (removing the workspace; its semantics are unchanged — cleanup must
  tolerate already-removed containers). Failure behavior: quiesce failure
  ⇒ immediate destroy, typed tooling failure, no artifacts; export
  failure ⇒ destroy still runs; destroy failure after export ⇒ artifacts
  stand, failure surfaced. Timeout cleanup follows the same order with
  best-effort export. Reports are captured from runner-owned files and
  captured stdout/stderr read only after quiescence.
  Re-digest-with-lineage on later mutation is 2-11's concern; this
  ticket must simply never digest before quiescence.
- A bundle must round-trip: `git bundle verify` + clone-from-bundle
  reproduces exactly the exported range (tested).

**N4 — Deterministic test stage.** For `kind: deterministic` (`test`): no
model traffic (its allowlist already excludes the gateway host), no agent;
the runner materializes the input `patch.v1` into the workspace per the
N2 materialization rule (tests run against the patched tree, never the
base), executes the declared test command in the sandbox, captures
stdout/stderr/exit status into a `test-report.v1` artifact in the CAS, and
derives the contract's pass-fail verdict from the exit status.
- **Test-command source ruling (E-SALSA-2-10-01, resolved).** The command
  is supplied as a digest-addressed **`test-command.v1` input artifact**:
  a UTF-8 JSON document `{"argv": ["…", …], "cwd": "relative/path"}`.
  `argv` is executed directly (no shell interpolation — deterministic and
  injection-safe); `cwd` is relative to the workspace root. This ticket is
  **authorized to amend `contracts/stages/test.v0.json`** to add
  `test-command.v1` to its `inputs` (contracts/stages is not locked;
  version-bump precedent SALSA-2-16; test.v0 has no downstream consumer
  yet — the execution workflow is unbuilt until 2-11). The runner
  fail-closes if the artifact is absent or malformed. Producing the
  artifact at dispatch time is 2-11/2-12's concern; N7's tests produce it
  as a fixture.

**N5 — Contract enforcement in the runner.** Budgets: wall time via the
sandbox timeout; `cost_usd` and `max_agent_turns` enforced by gateway
accounting surfaced through the facade (mid-stage refusal taxonomy classes
already exist in `crates/stage-runner`). Retry: honor each contract's
`retry.class` (`transport-only` for probabilistic stages; `none` for
test). **Idempotency scope ruling (E-SALSA-2-10-04, resolved):** this
ticket provides **content-addressed write idempotency only** — a re-run
producing identical bytes is a digest-level no-op (the CAS provides
this). Durable `{idempotency_key → digest}` claim-binding and
differing-bytes mismatch detection are **workflow-composition state,
deferred to SALSA-2-11** (whose authoring must include an atomic claim
operation; related check: SALSA-2-08 three-way digest binding). The
runner makes no cross-run idempotency claims. `tool_allowlist` is
empty in all four contracts — no additional tools are granted.

**N6 — Routing config for execution stages.** Add `code`, `review`, and
`fix` routes to `config/routing.v2.toml` honoring the contracts'
`model_route` (`codegen` tier for code/fix; `strong` tier with
`different-model` independence for review — the review model must differ
from the code/fix model). Model-name literals are permitted **only** in
`config/`. `test` gets no route (deterministic, fail-closed lookup is
correct behavior).

**N7 — Tests.**
- Unit tests with a fake command runner / fake gateway covering: facade
  identity+token fail-closed paths (unregistered/revoked token rejected;
  registered token reusable across multiple requests) and attribution
  delegation; single-session-per-registration accounting continuity;
  runner sequencing (provision → materialize → launch → exec → wait →
  quiesce → export/digest → destroy); the materialization chain with a
  fixture bundle
  (verify → fetch → checkout; wrong-base bundle and head mismatch both
  fail before invocation); HEAD-advance verification; bundle export range
  correctness; test-stage verdict from exit status; budget-refusal
  taxonomy mapping.
- One live `#[ignore]` conformance test (Docker + network required) that
  runs a minimal real `code` stage end-to-end in the sandbox against the
  live facade and asserts a verified bundle lands in the CAS. Must clean
  up all stage resources even on failure.

## Acceptance criteria

1. A sandboxed agent can complete a governed model call through the stage
   proxy → `host.docker.internal` → facade → gateway, with the resulting
   attribution row carrying the correct stage identity (live test).
2. Requests to the facade without the minted token, with a stage identity
   that does not match the token's registration, or with a token outside
   its registration window (never registered / already revoked) are
   rejected; a registered token is reusable across a multi-turn stage
   (unit-tested fail-closed + reuse).
2a. For `review`, `fix`, and `test`, the stage starts only after the input
   `patch.v1` is verified and checked out: workspace `HEAD` equals the
   bundle head and the bundle base equals the pinned ref; wrong-base or
   head-mismatch bundles fail before invocation (unit-tested with fixture
   bundles).
3. A `code` stage run produces a CAS-stored `patch.v1` git bundle that
   verifies and clones to exactly the commits the agent made (live test);
   digests are computed only post-quiescence and pre-destroy per the N3
   ordering (unit-tested ordering, including quiesce-failure and
   export-failure paths).
4. The `test` stage produces `test-report.v1` and a pass-fail verdict from
   exit status with zero model traffic, with the command taken from a
   `test-command.v1` fixture artifact and a missing/malformed command
   artifact failing closed (unit-tested with fake runner).
5. Budgets, retry classes, and content-addressed write idempotency behave
   per contract as scoped by N5 (unit-tested, including at least one
   mid-stage budget refusal).
6. `config/routing.v2.toml` routes code/review/fix per N6 and the review
   route differs from the code/fix route (asserted by a config test).
7. Standard DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`; plus `npm test` in `contracts/tests`.

## Out of scope (forbidden)

- Restate workflow composition, verdict-routing loops (review→fix→review),
  evidence envelope appending, re-digest lineage — SALSA-2-11.
- Approval reservation/consumption — SALSA-2-05 / SALSA-2-08.
- Operator dispatch CLI — SALSA-2-12.
- PR opening / Plane B — later.
- Any change to `contracts/schemas/*`; any change to `contracts/stages/*`
  **except** the single E-SALSA-2-10-01-authorized addition of
  `test-command.v1` to `test.v0.json` `inputs`; any behavioral change to
  the sandbox crate's existing launch/wait/destroy semantics (additive
  helpers — including the N3 `quiesce` operation — are fine).
- Exposing the facade on a non-loopback interface, adding authn schemes
  beyond the per-launch token, or any provider call path that bypasses
  `model_gateway::Gateway`.

## Permitted new dependencies

Only crates **already present in `crates/Cargo.lock`** may be added as
direct dependencies (e.g. `axum`/`hyper`/`tower` arrive via
`restate-sdk`'s `http_server` feature; `uuid`, `sha2`, `tempfile`,
`reqwest` are in-tree). Anything not already in the lock = escalate.

## Validation

Standard DoD (AC 7) from `crates/`, plus the live conformance test run
with Docker and the Plane A image built (`infra/plane-a/build.sh`),
documented in the exit report with verbatim output. Record any live-run
preconditions (compose stack, ports) explicitly.

## Verified premises (re-verify before relying; do not trust line numbers)

- `crates/model-gateway/src/lib.rs`: in-process only — `Gateway::new`,
  `Gateway::start_session`, `GatewayRequest`, `AttributedResponse`,
  `SpanSink`; no listener.
- `crates/sandbox/src/lifecycle.rs`: `launch(config, workspace,
  request_id, stage_id, stage_name, timeout, explicit_environment) ->
  SandboxHandle`; non-consuming `wait(&handle)` / `destroy(&handle)`.
- `crates/sandbox/src/workspace.rs`: `provision_workspace(workspace_root,
  repository, pinned_ref, request_id, stage_id) -> WorkspaceHandle`.
- `config/plane-a.toml`: allowlists — code/fix include
  `host.docker.internal` + git/crates hosts; review is gateway-only; test
  has crates hosts only (no gateway).
- `contracts/stages/*.v0.json`: shapes as cited in N2–N5 (inputs,
  `expected_outputs`, `verdict_spec`, `budgets`, `retry`,
  `idempotency_key`, `model_route`, `skill_ref`, empty `tool_allowlist`).
- `config/routing.v2.toml`: routes keyed by frozen stage name, fail-closed
  on missing route, no tier fallback.
- Sandbox image ships Codex CLI `rust-v0.171.0` (SALSA-2-09 Dockerfile),
  SHA-256-verified at image build.
