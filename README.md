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
