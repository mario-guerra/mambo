# FAB — Factory for Agentic Builds

> An AI-native software fab that industrializes the
> [SOLO Protocol](https://marioguerra.xyz/solo-protocol/): a governed,
> evidence-producing pipeline that turns qualified intent into draft pull
> requests, with autonomy scaled by risk and track record. Like a
> semiconductor fab, it is built on lot traceability (hash-chained
> evidence per request), yield economics (cost per accepted outcome), and
> versioned process changes (audit-visible model routing) — not vibes.

**Status:** Phase 0 — architecture, contracts, and decision records. No runtime yet.

## Thesis

Code is being demoted to a managed output; engineering value is moving to the
governance layer. The SOLO Protocol proved this works for a single operator
running manual slash-command loops (plan → critique → revise → confidence gate
→ tickets → code → review → fix → test). FAB automates those loops as
durable, policy-governed workflows:

- Every probabilistic step runs inside a **deterministic envelope**: typed
  contracts, bounded authority, budgets, checkpoints, and a defined failure path.
- Every change carries an **evidence envelope**: what ran, what it cost, what
  was checked, who or what approved it.
- **Autonomy is a policy outcome**, not a hardcoded step: approval requirements
  are a function of risk tier × measured track record, with a permanent
  human-sampling floor that feeds evaluation datasets.
- One **control plane**, multiple **execution planes** — including a local
  macOS plane, because real workloads (iOS apps) demand it.

## Architecture at a glance

Snapshots of the interactive [Archify documents](architecture-artifacts/README.md);
each links to its JSON source of truth. Open the `.html` files locally for
the guided, explorable versions.

### System architecture

Intent enters through intake, the policy engine classifies risk, durable
workflows (Restate) drive stages against isolated execution planes, every
model call flows through the metered gateway, and every step lands in the
tamper-evident evidence store before a draft PR goes out.

[![FAB system architecture](architecture-artifacts/png/factory-system.architecture.png)](architecture-artifacts/factory-system.architecture.json)

<details>
<summary>Text version (terminal-friendly)</summary>

```
 intent (ticket / CLI / chat)
        │
        ▼
 ┌─────────────────────────── control plane (Rust) ───────────────────────────┐
 │  intake → policy/risk engine → durable orchestration (Restate)             │
 │     │            │                    │                                    │
 │     │            │        ┌───────────┴───────────┐                        │
 │     │            │        ▼                       ▼                        │
 │     │            │   planning loop           execution loop               │
 │     │            │   architect→critique→     code→review→fix→test         │
 │     │            │   revise→happy gate       (isolated workspace)         │
 │     │            │        │                       │                        │
 │     │            ▼        ▼                       ▼                        │
 │  model gateway (routing, budgets, attribution)  evidence store             │
 └─────────────────────────────────────────────────────────────────────────────┘
        │                                             │
        ▼                                             ▼
 execution planes (local macOS / Linux containers)   draft PR + rendered
 running headless CLI agents with versioned skills   evidence envelope
```

</details>

### Planning loop

The critique/revise loop per reference-architecture §12 Amendment A1: a
revised plan always returns to critique; the happy gate is entered only on
a critique GO; loop exhaustion escalates to a human.

[![Planning loop workflow](architecture-artifacts/png/planning-loop.workflow.png)](architecture-artifacts/planning-loop.workflow.json)

### Plan request sequence

[![Plan request sequence](architecture-artifacts/png/plan-request.sequence.png)](architecture-artifacts/plan-request.sequence.json)

### Evidence data flow

[![Evidence data flow](architecture-artifacts/png/evidence-flow.dataflow.png)](architecture-artifacts/evidence-flow.dataflow.json)

### Request lifecycle

[![Request lifecycle](architecture-artifacts/png/request-lifecycle.lifecycle.png)](architecture-artifacts/request-lifecycle.lifecycle.json)

## Where it runs and how it's governed

**Deployment: local-first, cloud-ready.** The control plane is a
docker-compose stack — Restate (self-hosted, single binary), the Rust
control-plane services, and Postgres for evidence and attribution — runnable
on a Mac or any Docker host. Nothing assumes a cloud provider; contracts are
plane-neutral, so cloud-hosting later is a re-deployment, not a redesign
([ADR-0001](docs/architecture/adr/ADR-0001-durable-orchestration-restate.md),
[ADR-0005](docs/architecture/adr/ADR-0005-execution-planes.md)).

**Execution: one control plane, two isolated planes.** Plane A (default)
runs each stage in an ephemeral Linux container from a pinned image, on an
internal network whose only egress is a forward proxy enforcing a per-stage
domain allowlist — proxy denials are logged policy events. Plane B is a
registered local macOS worker for workloads that genuinely require it
(Xcode/iOS), with a two-UID split between the supervising worker and the
sandboxed agent ([ADR-0005](docs/architecture/adr/ADR-0005-execution-planes.md)).

**Repo and data access: machine principal, never user credentials.** The
factory authenticates as a GitHub App installed per repository with minimum
permissions (contents, PRs, checks). Stage adapters mint installation tokens
scoped to the single repo named in the request envelope and actively revoke
them at stage completion; a failed revocation is a paged security event and
a typed exception in the evidence — the audit trail cannot claim a bound
that wasn't enforced. Repos are pinned `repo@sha` per request; model access
flows only through the metered gateway with per-stage ephemeral credentials
([ADR-0004](docs/architecture/adr/ADR-0004-identity-github-app.md),
[ADR-0006](docs/architecture/adr/ADR-0006-model-gateway.md)).

**Authorization: policy as data, humans where it counts.** Every request
carries declared risk, authority, and budgets; the policy engine classifies
against versioned risk tiers and records its decision as evidence. The App
cannot approve its own PRs — human review is enforced by GitHub branch
protection for every tier in v1, and autonomy is earned per-tier through a
track-record ratchet, never assumed
([risk-tiers](docs/policies/risk-tiers.md),
[ADR-0004](docs/architecture/adr/ADR-0004-identity-github-app.md)).

**Evidence: tamper-evident by construction.** Every request produces one
evidence envelope — stages, verdicts, model invocations, costs, policy
decisions, outcome — appended to a SHA-256 hash-chained store where rows
are *grant-level* immutable (the writer role cannot UPDATE or DELETE;
conformance-tested). A `fab verify-chain` tool runs on a daily timer and
before any autonomy decision
([ADR-0007](docs/architecture/adr/ADR-0007-observability.md)).

**Observability: traces, attribution, and audit are one fabric.** Every
stage emits OpenTelemetry spans (GenAI semantic conventions; Jaeger in the
dev stack); every model invocation writes an attribution row (tokens, cost,
model, routing-table version); consistency tests join evidence ↔ spans ↔
attribution so the three stories cannot diverge silently. Cost per accepted
outcome is computed from attribution actuals, not estimated
([ADR-0007](docs/architecture/adr/ADR-0007-observability.md),
[ADR-0006](docs/architecture/adr/ADR-0006-model-gateway.md)).

## Repository layout

| Path | Purpose |
|---|---|
| `docs/architecture/` | Reference architecture and ADRs (the design of record) |
| `docs/policies/` | Risk tiers, autonomy ratchet, sampling policy |
| `docs/enterprise-gap-ledger.md` | Every deliberate scope cut vs. the enterprise design, with the scaling path |
| `contracts/` | Canonical envelope schemas (JSON Schema, versioned) — the primary integration boundary |
| `.agent/` | Versioned skills library (SOLO workflow personas consumed by factory stages) |
| `crates/` | Rust workspace (Phase 1+) |

## Design lineage

The architecture derives from a private research corpus (evidence-labeled
requirements, decision candidates, contradictions, and failure modes distilled
from practitioner interviews and Uber's agentic software factory). The corpus
is intentionally untracked; ADRs cite its stable IDs (`SF-DEC-*`, `SF-Q-*`,
`SF-CON-*`) so decisions remain traceable without publishing the sources.

## Build phases

1. **Phase 0 (this)** — contracts, ADRs, policies, reference architecture.
2. **Phase 1** — the Planning Loop as the first durable workflow (read-only,
   zero blast radius): architect → critique → revise → happy gate → tickets,
   producing a versioned planning package + evidence.
3. **Phase 2** — the Execution Loop: ticket → bounded coding agent → adversarial
   review → fix → test → **draft PR with evidence envelope rendered as a PR
   comment**. No auto-merge until the ratchet earns it.
4. **Phase 3** — second contrasting repo, dashboard, kill switches, metrics
   (cost per accepted PR, acceptance rate, human-touch rate), launch collateral.

The factory is built *by* the protocol it industrializes: its own features are
planned by its planning pipeline as soon as that pipeline exists.
