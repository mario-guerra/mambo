# ADR-0005: One control plane, two execution planes (Linux containers + local macOS)

**Status:** Accepted · **Date:** 2026-11-15 · **Owner:** Mario Guerra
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
- **Plane B — local macOS worker:** a registered worker process on the Mac for
  stages whose `execution_profile` requires `macos` (Xcode builds,
  simulators). The worker runs as a **dedicated OS user account**
  (`solo-worker`) with its own login Keychain and a dedicated workspace
  directory: the operator's Keychain — holding the GitHub App private key,
  provider keys, and signing identities — is inaccessible from the worker's
  user context (ADR-0004). Default iOS builds are **unsigned, simulator-only**;
  signing stages are T3 and human-attended. **Known gap:** plane B has no
  network egress enforcement in v1 (macOS per-user egress filtering is a
  materially bigger build); this is recorded honestly in the gap ledger rather
  than papered over, and is bounded by the plane's allowlisted stage types and
  per-stage scoped tokens.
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
- Negative: two worker implementations to maintain; macOS plane isolation is
  honest-but-weaker (user-account separation, no egress enforcement) and must
  be stated plainly in collateral.
- The gap ledger maps plane B → enterprise equivalents (dedicated macOS build
  fleet / MDM-managed runners) and plane A → Kubernetes/landing-zone workers.
