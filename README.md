<div align="center">

<img src="assets/brand/mambo-logo-mark.svg" width="150" alt="MAMBO — amber folded-ribbon mark">

# MAMBO

**MOSTLY AUTONOMOUS · MANAGED BUILD ORCHESTRATION**

*A coding agent is a power tool. MAMBO is the factory that operates it —
and merges itself when the evidence bar clears.*

[![Rust](https://img.shields.io/badge/rust-pinned_toolchain-B45309?logo=rust&logoColor=white)](crates/)
[![unsafe](https://img.shields.io/badge/%23!%5Bforbid(unsafe__code)%5D-enforced-D97706)](crates/)
[![evidence](https://img.shields.io/badge/evidence-SHA--256_hash--chained-F59E0B)](docs/architecture/adr/ADR-0007-observability.md)
[![deployment](https://img.shields.io/badge/deployment-local--first-2D2A26)](docs/architecture/adr/ADR-0010-deployment-topology.md)
[![lineage](https://img.shields.io/badge/industrializes-the_SOLO_Protocol-0B7A54)](https://marioguerra.xyz/solo-protocol/)

[**mambo.build**](https://mambo.build) · [Architecture](docs/architecture/) · [Field guide](docs/software-factory-field-guide.md) · [Gap ledger](docs/enterprise-gap-ledger.md)

</div>

---

> An AI-native software assembly line that industrializes the
> [SOLO Protocol](https://marioguerra.xyz/solo-protocol/): a governed,
> evidence-producing pipeline that turns qualified intent into draft pull
> requests, with autonomy scaled by risk and track record. Like a
> semiconductor fabrication plant, it is built on lot traceability
> (hash-chained evidence per request), yield economics (cost per accepted
> outcome), and versioned process changes (audit-visible model routing) — not
> vibes. You define the merge evidence bar — scaling with **blast radius ×
> reversibility**. When every independent check clears on the hash chain,
> MAMBO ships. When doubt or risk spikes, it fails closed and wakes you with
> a cryptographic receipt.

> **Naming lineage.** This project was developed under the working name
> **SALSA** (*Software Assembly Line with Supervised Autonomy*). Ticket IDs
> (`SALSA-N-NN` / `SF-1-NN`), commit subjects, evidence-chain records, and the
> current CLI binary `salsa` retain the historical name until the Phase B
> functional rename lands (see
> [docs/mambo-rebrand-plan.md](docs/mambo-rebrand-plan.md)). The repository
> itself was renamed `mario-guerra/salsa` → `mario-guerra/mambo` on
> 2026-12-02; history is immutable and stays SALSA.

**Status:** Phases 0–2 are **closed** and Phase 3 hardening is **complete**:
the factory plans its own tickets, executes them in sandboxed stages, gates
them with adversarial review and a deterministic test arbiter, dispositions
its own escalations under recorded human authority, and publishes with
digest-after-verify admission — every verdict and dollar on a verified
hash chain. Recent tickets (SALSA-3-25/-27/-28) closed end-to-end through
the machine. The launch-blocking remainder (second harness, work-item
status, and the ADR-0012 program layer: epic → PM stage → architecture →
ticket DAG → dependency-aware dispatch → rollup) is in flight — partly
being built by the factory itself.

## What exists today

- **12 accepted ADRs** + a versioned reference architecture with a formal
  amendment discipline — frozen, change-controlled, every decision traceable
  to corpus evidence ([docs/architecture/](docs/architecture/))
- **3 versioned JSON Schema contracts** (request envelope, stage contract,
  evidence envelope) guarded by a **64-test invariant suite** — conditionals
  enforce things like "evaluators never grade their own work" and "a budget
  refusal cannot be recorded as success" at the schema level ([contracts/](contracts/))
- **Risk-tier policy** with an autonomy ratchet: approval requirements are a
  function of tier × measured track record, with a permanent human-sampling
  floor ([docs/policies/](docs/policies/))
- **10 verbatim critique records** — the adversarial review trail that froze
  Phase 0, kept as evidence, not summarized ([docs/critiques/](docs/critiques/))
- **80+ sprint tickets across three build phases** with dependency graphs,
  per-ticket allowlists, and binary acceptance criteria — scoped so
  code-writing models execute tickets, not interpretations; every escalation
  and its resolution is on the record ([docs/tickets/](docs/tickets/),
  [docs/reports/](docs/reports/))
- **An enterprise gap ledger**: every deliberate n=1 scope cut against the
  enterprise-scale design, each with its scaling path
  ([docs/enterprise-gap-ledger.md](docs/enterprise-gap-ledger.md))
- **Rust workspace** (19 crates, toolchain-pinned, `unsafe` forbidden) — the
  working factory: durable Restate workflows for the planning and execution
  loops, metered model gateway with streaming transport, hash-chained
  Postgres evidence store, policy engine, sandboxed stage runner, operator
  dashboard, and the `salsa` operator CLI ([crates/](crates/))

## Thesis

Code is being demoted to a managed output; engineering value is moving to the
governance layer. The SOLO Protocol proved this works for a single operator
running manual slash-command loops (plan → critique → revise → confidence gate
→ tickets → code → review → fix → test). MAMBO automates those loops as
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

[![MAMBO system architecture](architecture-artifacts/png/factory-system.architecture.png)](architecture-artifacts/factory-system.architecture.json)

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

<details>
<summary><b>More views:</b> plan request sequence · evidence data flow · request lifecycle</summary>

### Plan request sequence

[![Plan request sequence](architecture-artifacts/png/plan-request.sequence.png)](architecture-artifacts/plan-request.sequence.json)

### Evidence data flow

[![Evidence data flow](architecture-artifacts/png/evidence-flow.dataflow.png)](architecture-artifacts/evidence-flow.dataflow.json)

### Request lifecycle

[![Request lifecycle](architecture-artifacts/png/request-lifecycle.lifecycle.png)](architecture-artifacts/request-lifecycle.lifecycle.json)

</details>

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
conformance-tested). A `salsa verify-chain` tool runs on a daily timer and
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
| `docs/architecture/` | Reference architecture (+ amendments) and ADRs — the design of record |
| `docs/policies/` | Risk tiers, autonomy ratchet, sampling policy |
| `docs/critiques/` | Verbatim adversarial critique records (rounds 1–10) that froze Phase 0 |
| `docs/tickets/` | Sprint ticket packages — the work orders code-writing models execute |
| `docs/reports/` | Ticket deliverables: spike reports, exit reports, escalations |
| `docs/enterprise-gap-ledger.md` | Every deliberate scope cut vs. the enterprise design, with the scaling path |
| `contracts/` | Versioned JSON Schema envelopes + the invariant test suite — the primary integration boundary |
| `architecture-artifacts/` | Interactive Archify diagrams (JSON sources, HTML viewers, README snapshots) |
| `assets/brand/` | MAMBO brand marks (amber folded-ribbon logo + mono variant) |
| `.agent/` | Versioned skills library (workflow personas consumed by factory stages) |
| `crates/` | Rust workspace: contracts, intake, policy, orchestration, stage-runner, model-gateway, gh, evidence, `salsa` CLI |
| `AGENTS.md` | Bootstrap contract for code-writing model sessions (locked) |
| `.lockedfiles` | T3-locked paths no agent may modify — the machine-readable freeze |

## Design lineage

The architecture derives from a private research corpus (evidence-labeled
requirements, decision candidates, contradictions, and failure modes distilled
from practitioner interviews and Uber's agentic software factory). The corpus
is intentionally untracked; ADRs cite its stable IDs (`SF-DEC-*`, `SF-Q-*`,
`SF-CON-*`) so decisions remain traceable without publishing the sources.

## Build phases

1. **Phase 0 — done, frozen** — contracts, ADRs, policies, reference
   architecture; accepted at critique round 10 with zero material findings.
2. **Phase 1 — done** — the Planning Loop as the first durable workflow
   (read-only, zero blast radius): architect → critique → revise → happy gate
   → tickets, producing a versioned planning package + evidence. Exit
   criterion met: the factory planned one of its own Phase 2 tickets
   end-to-end with a verified evidence chain, including an escalation
   resolved by explicit human disposition
   ([exit report](docs/reports/phase-1/SF-1-19-exit-report.md)).
3. **Phase 2 — done** — the Execution Loop: ticket → bounded coding agent → adversarial
   review → fix → test → **draft PR with evidence envelope rendered as a PR
   comment**. No auto-merge until the ratchet earns it. Exit criterion met:
   a factory ticket executed end-to-end in the sandbox loop with
   digest-after-verify publication.
4. **Phase 3 — hardening complete** — kill switch, daily spend ceiling,
   deterministic publish guards, secret/dependency scanning, dashboard,
   runs index and timeline, backup/DR, plan-execution closure
   (`salsa execute`: the factory consumes its own plans — see
   [SALSA-3-24 exit note](docs/reports/phase-3/SALSA-3-24-exit-note.md)).
   SALSA-3-25/-27/-28 closed entirely through the pipeline: plan →
   approve → execute → disposition → publish → operator merge, every
   verdict and dollar on the chain. Launch-blocking remainder: the
   Claude Code harness pair (SALSA-3-31/-32), work-item status
   (SALSA-3-33), and the program layer (ADR-0012, SALSA-3-34…3-38:
   epic → PM stage → architecture → ticket DAG → dependency-aware
   dispatch → rollup).
5. **Phase 4 — queued** — MAMBO rebrand (SALSA-4-01…4-08) and launch
   collateral.

The factory is built *by* the protocol it industrializes: its own features are
planned by its planning pipeline as soon as that pipeline exists.
