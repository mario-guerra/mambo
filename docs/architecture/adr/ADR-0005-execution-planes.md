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
  after artifact extraction. Network egress restricted by allowlist (model
  gateway, GitHub, crates/package registries required by the stage).
- **Plane B — local macOS worker:** a registered worker process on the Mac for
  stages whose `execution_profile` requires `macos` (Xcode builds, simulators,
  signing). Isolation is weaker than containers (OS user + dedicated workspace
  directory + per-stage scoped tokens); this is an explicit, documented
  trade-off bounded by the plane's allowlisted stage types.
- **Plane selection** is deterministic: the orchestrator matches the request
  envelope's `execution_profile` + data constraints against registered plane
  capabilities; there is no silent fallback across planes (corpus: never
  silently cross a constraint boundary).

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Single cloud plane (e.g., Fly.io / AWS) | Rejected | Cannot build iOS targets; adds cost and latency for a daily-dogfooding tool whose operator owns capable hardware. |
| macOS VMs (Tart/UTM) for plane B isolation | Deferred | Better isolation for Xcode stages; disproportionate setup cost for v1. Gap-ledger item with a concrete upgrade path. |
| Everything local, no containers | Rejected | Loses workspace isolation and reproducibility (pinned images) that the evidence envelope depends on. |

## Consequences

- Positive: multi-plane scheduling, capability matching, and "no silent
  fallback" are real, demonstrable behaviors from Phase 2 on.
- Negative: two worker implementations to maintain; macOS plane isolation is
  honest-but-weaker and must be stated plainly in collateral.
- The gap ledger maps plane B → enterprise equivalents (dedicated macOS build
  fleet / MDM-managed runners) and plane A → Kubernetes/landing-zone workers.
