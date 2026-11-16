# ADR-0005: One control plane, two execution planes (Linux containers + local macOS)

**Status:** Draft · **Date:** 2026-11-17 (drafted 2026-11-15; the 2026-11-16 freeze was rescinded as premature — acceptance awaits a zero-material-findings critique round, see [README.md](README.md)) · **Owner:** Mario Guerra
**Corpus traceability:** SF-DEC-001 (one logical control plane, multiple execution planes), SF-LIFE-008, §3.14 execution architecture, SF-Q-013 (first execution plane).

## Context

Target workloads include iOS mobile apps: building and testing them **requires
macOS** — no cloud Linux sandbox can do it. Other workloads (Rust control
plane itself, web projects, the video-restoration app) run fine in Linux
containers. This forces the corpus's one-control-plane/multi-plane pattern as a
practical necessity, not demo theater.

## Decision

- **Control plane:** docker-compose stack (Restate + Rust control-plane
  services + Postgres for evidence/attribution) runnable on the Mac or any
  Docker host. Cloud-hostable later without redesign; contracts are
  plane-neutral.
- **Plane A — Linux containers:** default plane. Each stage runs in an
  ephemeral container from a pinned image: repo checkout snapshot, the stage
  skill, the CLI agent, toolchain. No persistent state; workspace destroyed
  after artifact extraction. **Egress mechanism:** stage containers sit on an
  internal Docker network with no direct route out; the only egress path is an
  HTTP(S) forward-proxy container enforcing a per-stage domain allowlist
  (model gateway, GitHub, crates/package registries named by the stage
  contract). Docker provides no built-in egress allowlisting — the proxy *is*
  the mechanism, and proxy denials are logged as policy events.
- **Plane B — local macOS worker, two UIDs by design:** a registered worker
  process on the Mac for stages whose `execution_profile` requires `macos`
  (Xcode builds, simulators). **The worker and the agent run as different
  OS users** — this is the load-bearing decision of the plane-B security
  model, because every per-user control below (file modes, PF rules, process
  kills, home resets) is vacuous if the supervisor and the supervised share
  a UID:
  - `solo-factory` — the worker daemon: polls for dispatches, holds the
    per-dispatch credential, spawns/kills the agent, collects and uploads
    artifacts, runs the inter-stage janitor. Its binary and config are
    owned by the operator and read-only to everything else.
  - `solo-worker` — the agent sandbox account: Xcode toolchain execution
    only, with its own login Keychain (holding no factory secrets) and a
    per-stage workspace.
    The operator's Keychain — GitHub App private key, provider keys,
    signing identities — is inaccessible from this context (ADR-0004).
  The worker spawns agents as `solo-worker` (and performs janitor actions)
  through an **enumerated sudoers whitelist** — specific commands, specific
  target user, no shell. Default iOS builds are **unsigned, simulator-only**;
  signing stages are T3 and human-attended.

  **Inter-stage hygiene (the janitor):** a stage's compromise must not
  outlive the stage. One-shot tokens alone don't give that: persistence in
  a writable user context is one line (`echo >> ~/.zshenv`, a
  `~/Library/LaunchAgents` plist), and a persistent same-UID process would
  own every later stage's workspace and outputs. So, between every two
  stages (and before the first), the worker, via the sudoers whitelist:
  1. terminates every process owned by `solo-worker`;
  2. `launchctl bootout user/<solo-worker uid>` — unloads the per-user
     launchd domain, killing planted LaunchAgents whether or not their
     plists still exist;
  3. clears `solo-worker`'s crontab;
  4. recreates `solo-worker`'s home from an operator-owned, read-only
     template — rc files, LaunchAgent plists, planted binaries, and
     PATH-shadowing shims do not survive;
  5. destroys and recreates the stage workspace.
  Agents are spawned with `env -i` and an explicit `PATH` of
  operator-owned, read-only toolchain directories, by direct `exec` — no
  login shell, so dotfiles planted *mid-stage* never execute in any
  process the factory starts. **What the janitor does not cover, stated:**
  the reset list is enumerated-deny (processes, launchd user domain, cron,
  home, workspace). Within a stage, a compromised agent still owns
  everything `solo-worker` can touch — including that stage's own outputs,
  which is the trust boundary (untrusted input, below). Files parked in
  world-writable paths (`/tmp`) survive resets but nothing in the clean-env
  direct-exec regime executes them. Kernel-level attack surface of a
  shared host is out of scope for user separation entirely; the Tart VM
  path (gap ledger #4/#19) is the structural fix.

  **Known gap:** plane B has no general network egress enforcement in v1
  (macOS per-user egress filtering is a materially bigger build); recorded
  honestly in the gap ledger rather than papered over, and bounded by the
  plane's allowlisted stage types and the controls above.
- **Control-plane services are not reachable from plane B's agents.** The
  control plane (Postgres, Restate, the forward proxy) shares the host with
  plane B, so "no egress enforcement on plane B" must not mean "agents can
  reach `localhost:5432`". The port matrix is the specification — every
  service, its bind, and who may connect; a surface absent from this table
  is a design change, not an oversight:

  | Service | Binds to | Published to host? | May connect | Credential |
  |---|---|---|---|---|
  | Postgres (evidence/attribution) | compose-internal | **No** | control-plane services only | per-service role passwords (no `trust`, no peer auth) |
  | Restate (admin + internal ingress) | compose-internal | **No** | control-plane services; operator via `compose exec` | admin token |
  | Egress forward proxy (plane A) | plane-A internal network | **No** | plane-A stage containers | per-stage allowlist config |
  | Intake API | loopback only | Yes (loopback) | operator CLI (operator user) | operator token |
  | Worker API (dispatch + results) | loopback only | Yes (loopback) | plane-B worker (`solo-factory` user) | worker-identity credential (file owned `solo-factory`, mode 0600) + per-dispatch one-shot token |

  Mechanisms, by layer:
  1. **No unauthenticated surfaces.** Everything in the table authenticates
     its callers; the two published endpoints are loopback-only.
  2. **Credential placement.** Control-plane service credentials live in the
     operator user's context (mode 0600); neither `solo-factory` nor
     `solo-worker` can read them. The **evidence-writer role's credentials
     exist only inside the compose network** (ADR-0007) — no execution
     plane, A or B, ever holds them, so a compromised agent cannot forge
     evidence rows with valid hash chains.
  3. **Per-user packet filter — made meaningful by the UID split.** A PF
     anchor denies the `solo-worker` user outbound connections to the two
     published loopback ports (PF matches on `user`). Under the earlier
     single-UID design this rule was vacuous: it would have either blocked
     the worker itself or blocked nothing, since every unpublished port is
     already unreachable and every published port was one the worker
     legitimately needed *as the same user*. With the agent on its own UID,
     the rule has a real subject: the worker (`solo-factory`) reaches the
     Worker API; the agent (`solo-worker`) reaches no control-plane port at
     all. This stays a bounded rule set for known local ports, not the
     general plane-B egress build (gap ledger #17).
  4. **Dispatch channel and one-shot tokens — the agent never holds a
     token.** The worker **long-polls the Worker API over loopback TLS**,
     authenticating with its worker-identity credential; a dispatch
     response carries the stage contract plus a **single-use token** bound
     to `{request_id, stage_id}`, authorizing exactly "upload
     results/artifacts for this stage", invalidated on first successful
     submission, and expiring at the stage's wall-time budget. The token
     lives in worker memory and is never written to the workspace, passed
     in the agent's environment, or readable from any `solo-worker`-owned
     file — the worker itself uploads the artifacts after the agent exits.
     A per-worker standing token was considered and rejected: readable
     state that outlives a stage would let one compromise submit results
     for **every future stage dispatched to the worker — including
     evaluator stages of other requests** — until rotation. One-shot
     minting is cheap at v1 scale (the control plane already constructs
     each dispatch).
  5. **Token reuse is a security event, not a transport error.** One-shot
     semantics create a free compromise detector, and it is claimed
     explicitly: if the control plane sees a second submission on a spent
     token, or the worker's own submission fails with *token already
     used*, that is near-certain evidence of exactly the compromise this
     section defends against. Both conditions **hold the request, pause
     dispatch to the plane, and page the operator**; they are explicitly
     carved out of ADR-0003's retryable transport-failure class so no
     implementer logs them as a retry and moves on.

  **Residual risk, stated adversarially:** *within* a stage, a compromised
  agent owns everything `solo-worker` can do — including tampering with its
  own workspace outputs before the worker uploads them. That is the trust
  boundary by design: agent output is untrusted input, parsed and validated
  by the control plane, and verdicts about it come from independent
  evaluator stages. *Across* stages, the claim is now conditional and said
  so: isolation holds **if** the UID split, sudoers whitelist, janitor
  reset, and clean-env spawn all work as specified — these are user-space
  controls on a shared host, not a hypervisor boundary, and a local
  privilege-escalation vulnerability defeats all of them at once. The Tart
  VM path (gap ledger #4/#19) replaces this conditional isolation with a
  structural one.
- **Plane selection** is deterministic and, in v1, *simple*: a static mapping
  from the request envelope's `execution_profile` to one of two planes — an
  `if` statement, not a scheduler. There is no silent fallback across planes
  (corpus: never silently cross a constraint boundary). Generalizing to
  capability-matching across N planes is a documented evolution path, not a
  v1 claim.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Single cloud plane (e.g., Fly.io / AWS) | Rejected | Cannot build iOS targets; adds cost and latency for a daily-dogfooding tool whose operator owns capable hardware. |
| macOS VMs (Tart/UTM) for plane B isolation | Deferred | Better isolation (and an egress-control point) for Xcode stages; disproportionate setup cost for v1. Gap-ledger item with a concrete upgrade path. |
| Everything local, no containers | Rejected | Loses workspace isolation and reproducibility (pinned images) that the evidence envelope depends on. |

## Consequences

- Positive: two genuinely different planes with deterministic selection and
  "no silent fallback" are real, demonstrable behaviors from Phase 2 on —
  presented as exactly that, not as a scheduler.
- Negative: two worker implementations to maintain, plus the plane-B janitor
  and sudoers whitelist as security-critical configuration (T3 paths); macOS
  plane isolation is honest-but-weaker (two-UID user-space separation with
  inter-stage resets, no general egress enforcement, no hypervisor boundary)
  and must be stated plainly in collateral.
- The gap ledger maps plane B → enterprise equivalents (dedicated macOS build
  fleet / MDM-managed runners) and plane A → Kubernetes/landing-zone workers.
