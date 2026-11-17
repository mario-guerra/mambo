# ADR-0005: One control plane, two execution planes (Linux containers + local macOS)

**Status:** Accepted · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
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
    only, with its own login Keychain (holding no standing factory secrets)
    and a per-stage workspace. For probabilistic stages it receives only an
    ephemeral model-gateway credential scoped to the current
    `{request_id, stage_id, route, budget}` and expiry; it receives no
    provider or dispatch credential.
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
  own every later stage's workspace and outputs. `solo-worker` has a fixed
  `maxproc` limit — sized for Xcode's legitimate fan-out (hundreds of
  concurrent compiler and simulator processes), not artificially low; the
  sweep's convergence rests on stop-before-kill, which terminates for any
  finite bound. Between every two
  stages (and before the first), the worker, via the sudoers whitelist:
  1. repeatedly enumerates and sends `SIGSTOP` to every process owned by
     `solo-worker` until a complete pass finds no process not already
     stopped; only then sends `SIGKILL` to the stopped set. Stopped
     processes cannot fork, so stop-before-kill closes the fork-loop race
     that a plain PID kill sweep loses, and `maxproc` bounds the
     enumeration the race is run against;
  2. `launchctl bootout user/<solo-worker uid>` — unloads the per-user
     launchd domain, killing planted LaunchAgents whether or not their
     plists still exist;
  3. clears `solo-worker`'s crontab and `at` queue. A non-empty crontab or
     `at` queue is itself recorded as a security event before clearing — no
     factory workload writes one, so finding an entry means a persistence
     attempt that would otherwise be silently destroyed by its own cleanup;
  4. recreates `solo-worker`'s home from an operator-owned, read-only,
     content-hashed template — rc files, LaunchAgent plists, planted
     binaries, and PATH-shadowing shims do not survive;
  5. destroys and recreates the stage workspace;
  6. **verifies the postcondition before dispatch:** zero processes owned by
     `solo-worker`, no loaded user launchd domain, an empty crontab, a home
     tree whose manifest and content hash exactly match the template, and a
     fresh empty workspace. Any mismatch is a security event: hold the
     request, pause the plane, and page the operator; warning-and-continue
     is forbidden.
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
  plane's allowlisted stage types and the controls above. Plane-B
  probabilistic stages therefore run only adapters that support a base-URL
  override and route through the factory model gateway. Subscription-auth
  and other direct-provider CLI modes are forbidden on this plane: their
  persistent OAuth state would either be erased by the janitor or become an
  exfiltratable standing credential that bypasses gateway budgets.
- **Only the model gateway is reachable from plane B's agents.** The control
  plane (Postgres, Restate, the forward proxy) shares the host with plane B,
  so "no egress enforcement on plane B" must not mean "agents can reach
  `localhost:5432`". The port matrix is the specification — every service,
  its bind, and who may connect; a surface absent from this table is a
  design change, not an oversight:

  | Service | Binds to | Published to host? | May connect | Credential |
  |---|---|---|---|---|
  | Postgres (evidence/attribution) | compose-internal | **No** | control-plane services only | per-service role passwords (no `trust`, no peer auth) |
  | Restate (admin + internal ingress) | compose-internal | **No** | control-plane services; operator via `compose exec` | admin token |
  | Egress forward proxy (plane A) | plane-A internal network | **No** | plane-A stage containers | per-stage allowlist config |
  | Model gateway | compose-internal + host loopback (TLS) | Yes (loopback) | plane-A stage containers **via the egress proxy** (network layer: proxy allowlist); `solo-worker` (network layer: the single PF allow — **stage scoping is enforced by the credential, not the network**: between stages the port stays reachable by the UID with nothing valid to present); control-plane services (compose network) | agents: per-stage model credential scoped to `{request_id, stage_id, route, budget, expiry}`; control-plane callers (orchestrator routing/eval calls): gateway service credential, held in the operator/compose context like other service credentials |
  | Intake API | loopback TLS only | Yes (loopback) | operator CLI (operator user) | operator token |
  | Worker API (dispatch + results) | loopback TLS only | Yes (loopback) | plane-B worker (`solo-factory` user) | worker-identity credential (file owned `solo-factory`, mode 0600) + per-dispatch one-shot token |

  Mechanisms, by layer:
  1. **No unauthenticated surfaces.** Everything in the table authenticates
     its callers; the three published endpoints are loopback-only.
  2. **Credential placement.** Control-plane service credentials live in the
     operator user's context (mode 0600); neither `solo-factory` nor
     `solo-worker` can read them. The **evidence-writer role's credentials
     exist only inside the compose network** (ADR-0007) — no execution
     plane, A or B, ever holds them, so a compromised agent cannot forge
     evidence rows with valid hash chains.
  3. **Per-user packet filter — made meaningful by the UID split.** A PF
     anchor **default-denies** the `solo-worker` user's connections to
     loopback and to the host's own interface addresses, with exactly two
     allows, each argued below: the published model-gateway port and a named
     local-fixture port range (PF matches on `user`). This
     is deliberately not a deny-list of factory ports: the host also runs
     the operator's other development life — dev databases, admin
     dashboards, Docker-published ports of unrelated projects — services
     that are unauthenticated precisely because "it's only loopback", and a
     richer target for a compromised agent than the internet. The rule
     protects the host from the agent, not just the factory. The second
     allow is priced deliberately: Xcode test suites routinely bind a local
     mock server and connect to it (HTTP stubs, local WebSocket fixtures),
     default-deny would fail those suites with a timeout that looks nothing
     like a policy decision, and PF cannot express "allow if the listener is
     owned by the same user". So the anchor also allows `solo-worker` →
     `127.0.0.1` within a named **fixture port range** (v1: 30000–31999);
     the stage contract schema's `execution_plane` field carries the range
     in its description (the one artifact stage authors actually read),
     factory service ports are assigned outside it, and the conformance gate
     asserts that disjointness. Two residuals, stated: the range is reserved
     **by convention** on the operator's host — anything else the operator
     binds in 30000–31999 is reachable by a compromised agent *by design*;
     and a fixture binding outside the range fails as a PF timeout, the same
     opaque failure this allow exists to avoid, so the stage runner's
     failure summary for plane-B connect timeouts names the fixture range as
     the first diagnostic. Internet
     egress for `solo-worker` stays open in v1 (Xcode stages legitimately
     fetch packages — SPM, CocoaPods); that remains gap #17. Under the earlier
     single-UID design this rule was vacuous: it would have either blocked
     the worker itself or blocked nothing, since every unpublished port is
     already unreachable and every published port was one the worker
     legitimately needed *as the same user*. With the agent on its own UID,
     the rule has a real subject: the worker (`solo-factory`) reaches the
     Worker API; the agent (`solo-worker`) reaches only the model gateway
     and its own test fixtures. This stays one anchor with two enumerated
     allows — still not the general plane-B egress build (gap ledger #17).
  4. **Dispatch channel and independently scoped stage credentials.** The
     worker **long-polls the Worker API over loopback TLS**, authenticating
     with its worker-identity credential. A probabilistic-stage dispatch
     carries two different capabilities. The **model credential** is passed
     to the agent in its clean process environment with the gateway base
     URL; it authorizes model calls only for the current
     `{request_id, stage_id, route, budget}` and expires with the wall-time
     budget. The **single-use submission token** authorizes exactly "upload
     results/artifacts for this stage", is invalidated on first successful
     submission, and never leaves worker memory: it is not written to the
     workspace, passed in the agent's environment, or readable from any
     `solo-worker`-owned file. The worker uploads after the agent is stopped.
     A per-worker standing token was considered and rejected: readable
     state that outlives a stage would let one compromise submit results
     for **every future stage dispatched to the worker — including
     evaluator stages of other requests** — until rotation. Per-stage
     minting is cheap at v1 scale (the control plane already constructs
     each dispatch).
  5. **Artifact collection treats the workspace as hostile.** Collection
     runs after janitor steps 1–3 — kill sweep, launchd bootout, *and*
     cron/`at` clearing. The third is load-bearing: cron jobs are spawned by
     the **system** cron daemon as `solo-worker` regardless of the user
     launchd domain's state, so killing surviving processes without clearing
     the crontab would leave a window where a planted entry fires a fresh
     process mid-collection. Collection completes before the home/workspace
     reset destroys the artifacts. The worker accepts only
     a bounded manifest of relative, traversal-free names. It opens the workspace root once and
     each artifact beneath that descriptor with `openat` + `O_NOFOLLOW`,
     then rejects anything whose canonical path escapes the root, whose
     `fstat` is not a regular file owned by `solo-worker` with link count 1,
     or whose per-file/aggregate size exceeds the stage contract's count
     and byte caps. FIFOs, devices, sockets, symlinks, hardlinks, and sparse
     files whose copied bytes exceed the cap are rejected. Accepted bytes
     are copied through bounded reads into a new `solo-factory`-owned staging
     file before upload; rendering uses an escaped generated label, never an
     agent-controlled path as markup. Thus the privileged uploader never
     follows an agent path to its own credential and never streams from a
     file the agent can continue mutating.
  6. **Token reuse is a security event, not a transport error.** One-shot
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
  structural one; it is a scheduled replacement with explicit adoption
  triggers (Alternatives, below).

  **Plane-B enablement and recurring conformance gate:** the plane cannot
  register until automated checks prove: (1) as `solo-worker`, the model
  gateway port succeeds; connects to the live Intake and Worker API ports
  fail; a connect to a representative non-factory loopback port **on which
  the harness has first bound a `solo-factory` listener** fails as a filter
  drop — the listener is load-bearing, because a vacant port's
  connection-refused would pass the probe with PF entirely unloaded; a
  bind-and-connect inside the fixture port range succeeds; and no factory
  service port falls inside that range; (2) the `solo-factory` 0600 worker credential and
  operator credentials cannot be read as `solo-worker`; (3) every attempted
  `sudo` command as `solo-worker` fails and the whitelist's enumerated
  commands — agent spawn, the janitor actions, and the conformance probe —
  alone match sudoers; (4) a fork-loop fixture is stopped and killed, a
  planted crontab fixture is detected as a security event before clearing,
  and every janitor postcondition above passes; and (5) symlink, FIFO,
  hardlink, traversal, oversized, over-count, and concurrent-mutation
  artifact fixtures are rejected without reading outside the workspace.
  Checks run at worker startup, after host configuration deployment, and
  daily; any failure pauses the plane and pages the operator.

  The harness itself runs as `solo-factory` and launches its as-`solo-worker`
  probes through one dedicated, enumerated sudoers entry — an operator-owned,
  read-only probe binary executed as `solo-worker`. That entry is part of
  the whitelist check (3) asserts, not an exception to it, and the harness
  and probe sources live in the same T3-locked `infra/plane-b/` tree as the
  janitor and sudoers files below.

  The canonical janitor and sudoers sources are repository files at
  `infra/plane-b/janitor` and
  `infra/plane-b/sudoers.d/solo-factory`; both covering globs are normative
  T3 entries in `.lockedfiles`. Deployment copies only from those reviewed
  sources, records their hashes, and the worker startup/daily gate compares
  host hashes and modes to the repository versions. Missing files or drift
  fail closed, so host-only edits cannot silently evade review. These
  files and their conformance harness are **plane-B registration
  prerequisites** — the plane cannot register until they exist and pass —
  and registration is bound to no phase: the factory's early milestones run
  entirely on plane A and need none of this stack (ref-arch §10
  verification bill).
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
| macOS VMs (Tart/UTM) for plane B isolation | Scheduled replacement (re-examined after critique round 6; triggers below) | See re-examination below — the original "disproportionate setup cost" verdict did not survive the mitigation stack built to avoid it. |
| Everything local, no containers | Rejected | Loses workspace isolation and reproducibility (pinned images) that the evidence envelope depends on. |

**Re-examination of the VM option (round 6).** The original verdict was
written before this ADR accumulated its current plane-B stack: a two-UID
model, sudoers whitelist, six-step verified janitor, PF anchor, hashed home
template, two-capability dispatch, hostile-collection discipline, a recurring
conformance gate, and repo-to-host drift detection — all explicitly
conditional (defeated at once by any local privilege escalation). Re-run
honestly: a per-stage `tart clone` **eliminates** the UID split, sudoers,
janitor, PF anchor, template, fork-loop fixture, and drift detection, and
supplies the egress-control point (gap #17) that the user-space stack never
provides; prebuilt Xcode guest images exist publicly (Cirrus Labs maintains
them for Tart), weakening the image-pipeline cost argument. What a VM does
**not** remove: the worker daemon, the two-capability dispatch protocol,
hostile artifact collection (a guest is still untrusted), and a reduced
conformance gate. The one load-bearing reason the user-space design keeps v1
is the **resource budget of the single shared host**: plane B runs on the
operator's daily-driver Mac beside the Docker control plane, and a macOS
guest with Xcode occupies tens of gigabytes of disk plus a reserved
multi-gigabyte RAM slice and adds virtualization overhead to builds, where
the user-space stack holds no comparable standing reservation. That advantage is real but
circumstantial — it holds for exactly one host profile — so the verdict is
no longer an open-ended deferral. **Adoption triggers**, first to occur: (a)
a dedicated or second macOS host becomes available; (b) any plane-B
conformance-gate failure in operation (evidence the user-space configuration
is too fragile to carry the boundary); (c) plane B graduating beyond
single-operator dogfooding — before any use where another party's requests or
code run through it. Recorded in gap ledger #4/#19.

## Consequences

- Positive: two genuinely different planes with deterministic selection and
  "no silent fallback" are real, demonstrable behaviors from Phase 2 on —
  presented as exactly that, not as a scheduler.
- Negative: two worker implementations to maintain, plus the plane-B janitor
  and sudoers whitelist as security-critical host configuration whose
  repository-canonical sources are T3 paths and whose deployed copies require
  drift checks; macOS plane isolation is honest-but-weaker (two-UID user-space
  separation with inter-stage resets, no general egress enforcement, no
  hypervisor boundary) and must be stated plainly in collateral.
- The gap ledger maps plane B → enterprise equivalents (dedicated macOS build
  fleet / MDM-managed runners) and plane A → Kubernetes/landing-zone workers.
