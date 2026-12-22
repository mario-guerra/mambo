<div align="center">

<img src="assets/brand/mambo-logo-mark.svg" width="150" alt="MAMBO: amber folded-ribbon mark">

# MAMBO

**MOSTLY AUTONOMOUS · MANAGED BUILD ORCHESTRATION**

*A coding agent is a power tool. MAMBO is the factory that operates it,
and merges itself when the evidence bar clears.*

[![Rust](https://img.shields.io/badge/rust-pinned_toolchain-B45309?logo=rust&logoColor=white)](crates/)
[![unsafe](https://img.shields.io/badge/%23!%5Bforbid(unsafe__code)%5D-enforced-D97706)](crates/)
[![evidence](https://img.shields.io/badge/evidence-SHA--256_hash--chained-F59E0B)](docs/architecture/adr/ADR-0007-observability.md)
[![deployment](https://img.shields.io/badge/deployment-local--first-2D2A26)](docs/architecture/adr/ADR-0010-deployment-topology.md)
[![lineage](https://img.shields.io/badge/industrializes-the_SOLO_Protocol-0B7A54)](https://marioguerra.xyz/solo-protocol/)

[**mambo.build**](https://mambo.build) · [Architecture](docs/architecture/) · [Field guide](docs/software-factory-field-guide.md) · [Gap ledger](docs/enterprise-gap-ledger.md) · [Glossary](docs/glossary.md)

</div>

---

> An AI-native software assembly line that industrializes the
> [SOLO Protocol](https://marioguerra.xyz/solo-protocol/): a governed,
> evidence-producing pipeline that turns qualified intent into draft pull
> requests, with autonomy scaled by risk and track record. Like a
> semiconductor fabrication plant, it is built on lot traceability
> (hash-chained evidence per request), yield economics (cost per accepted
> outcome), and versioned process changes (audit-visible model routing), not
> vibes. You define the merge evidence bar, scaling with **blast radius ×
> reversibility**. When every independent check clears on the hash chain,
> MAMBO ships. When doubt or risk spikes, it fails closed and wakes you with
> a cryptographic receipt.

## Why MAMBO

**MAMBO's entire thesis: untrusted agents, governed by policy and evidence.**
Every agent in the pipeline — builder, reviewer, and the operator agents that
run it — is assumed fallible and treated accordingly: bounded authority,
metered budgets, independent verification, and a hash-chained record of what
it did and what it merely claimed. Trust is never granted to a model; it is
earned by evidence, per change, every time.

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
- One **control plane**, multiple **execution planes**, including a local
  macOS plane, because real workloads (iOS apps) demand it.

## Using the factory

The unit of work is a **ticket**: a structured markdown file stating what
to build, what done means, and what is out of bounds. Risk tier, budget, and
git pin are derived from it at submission; a deterministic offline linter
refuses malformed work before a single model token is spent. The
[`draft-ticket` workflow](.agent/workflows/draft-ticket.md) turns an idea
into a conforming ticket interactively; the full operator guide is
[docs/operations/submitting-work.md](docs/operations/submitting-work.md).

```bash
# 1. Create the local environment file and fill in every value
cp infra/compose/.env.example infra/compose/.env

# 2. Bring up the control plane (builds the mambo CLI and service binaries,
#    recreates containers, restarts the host execution endpoint, smoke-checks);
#    local-first, zero GitHub required on the golden path
./scripts/control-plane-up.sh
export PATH="$PWD/crates/target/release:$PATH"

# 3. Install the pinned secret/dependency-advisory scanners, put them on
#    PATH, then confirm every host prerequisite the golden path needs
./scripts/setup-scanners.sh
source ~/.mambo-scanners/env.sh
mambo doctor

# 4. Author a ticket, then let the linter check it against the contract
mambo ticket lint docs/tickets/<phase>/<TICKET>.md

# 5. Submit: intake, planning, policy approval, and execution dispatch,
#    watched live to the terminal record (`plan` remains an alias)
mambo submit docs/tickets/<phase>/<TICKET>.md

# 6. Ratify the converged plan (digest-bound, single-consumption approval)
mambo approve plan

# 7. Execute: code → review → fix → test in an ephemeral sandbox;
#    member, digest, and approval identity derived from durable records
mambo execute <planning-request-id>

# 8. Publish the verified result tree as a local review branch
#    (or --target github for a draft PR with its evidence envelope)
mambo publish <execution-request-id>
```

At any point you can see exactly what the factory is doing and prove it
hasn't lied about it:

```bash
mambo runs                    # every run: queue, sub-status, activity, spend
mambo runs show <request-id>  # one run's full timeline: stages, verdicts, dollars
mambo runs spend              # cost roll-ups per ticket
mambo escalation list         # everything waiting on a human decision
mambo verify-chain            # recompute the evidence hash chain end to end
mambo kill <request-id>       # stop a run; the kill itself becomes evidence
```

When the factory hits doubt (a critique that won't converge, a budget
breach, a policy denial), it **fails closed and escalates**: the run parks,
`mambo escalation list` shows the defect, and a human disposition is recorded
on the chain before anything moves again. Run `mambo escalation resolve --help`
for the complete governed resolution syntax.

## Architecture at a glance

Snapshots of the interactive [Archify documents](architecture-artifacts/README.md);
each links to its JSON source of truth. Open the `.html` files locally for
the guided, explorable versions.

### End-to-end pipeline

The complete high-level factory path is now captured in one diagram: program
or direct-ticket intake → ratified design → dependency-aware dispatch →
member plan/code/verify/review → guarded publication and evidence-gated merge.

The snapshot below is stale: the design-verification gate has been retired.
The linked JSON reflects the current architecture-review path.

[![MAMBO end-to-end pipeline](architecture-artifacts/png/mambo-end-to-end-pipeline.workflow.png)](architecture-artifacts/mambo-end-to-end-pipeline.workflow.json)

### Control plane architecture

Intent enters through intake, policy bounds authority, durable workflows
(Restate) drive stages against isolated execution planes, the portable model
gateway meters every call, and evidence/CAS facts drive guarded delivery,
merge policy, and operator read models.

[![MAMBO control plane architecture](architecture-artifacts/png/factory-system.architecture.png)](architecture-artifacts/factory-system.architecture.json)

<details>
<summary>Text version (terminal-friendly)</summary>

```
 epic / direct ticket
        │
        ▼
 intake + durable admission ──→ policy + budget ──→ Restate workflows
        │                                                    │
        │ program path                                       ├─ planning: PM/PRD → Gate P
        ├────────────────────────────────────────────────────┤  → architecture → critique
        │                                                    │  → ticket DAG → Gate D
        │                                                    └─ member path: plan → code → verify → review
        ▼
 model gateway ──→ isolated Linux / macOS stages ──→ evidence + CAS + hash chain
                                                              │
                                                              ▼
                                            local review branch / GitHub PR → merge engine → result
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
docker-compose stack of Restate (self-hosted, single binary), the Rust
control-plane services, and Postgres for evidence and attribution; it runs
on a Mac or any Docker host. Nothing assumes a cloud provider; contracts are
plane-neutral, so cloud-hosting later is a re-deployment, not a redesign
([ADR-0001](docs/architecture/adr/ADR-0001-durable-orchestration-restate.md),
[ADR-0005](docs/architecture/adr/ADR-0005-execution-planes.md)).

**Execution: one control plane, two isolated planes.** Plane A (default)
runs each stage in an ephemeral Linux container from a pinned image, on an
internal network whose only egress is a forward proxy enforcing a per-stage
domain allowlist; proxy denials are logged policy events. Plane B is a
registered local macOS worker for workloads that genuinely require it
(Xcode/iOS), with a two-UID split between the supervising worker and the
sandboxed agent ([ADR-0005](docs/architecture/adr/ADR-0005-execution-planes.md)).

**Repo and data access: machine principal, never user credentials.** The
factory authenticates as a GitHub App installed per repository with minimum
permissions (contents, PRs, checks). Stage adapters mint installation tokens
scoped to the single repo named in the request envelope and actively revoke
them at stage completion; a failed revocation is a paged security event and
a typed exception in the evidence; the audit trail cannot claim a bound
that wasn't enforced. Repos are pinned `repo@sha` per request; model access
flows only through the metered gateway with per-stage ephemeral credentials
([ADR-0004](docs/architecture/adr/ADR-0004-identity-github-app.md),
[ADR-0006](docs/architecture/adr/ADR-0006-model-gateway.md)).

**Authorization: policy as data, humans where it counts.** Every request
carries declared risk, authority, and budgets; the policy engine classifies
against versioned risk tiers and records its decision as evidence. The App
cannot approve its own PRs; human review is enforced by GitHub branch
protection for every tier in v1, and autonomy is earned per-tier through a
track-record ratchet, never assumed
([risk-tiers](docs/policies/risk-tiers.md),
[ADR-0004](docs/architecture/adr/ADR-0004-identity-github-app.md)).

**Evidence: tamper-evident by construction.** Every request produces one
evidence envelope (stages, verdicts, model invocations, costs, policy
decisions, outcome) appended to a SHA-256 hash-chained store where rows
are *grant-level* immutable (the writer role cannot UPDATE or DELETE;
conformance-tested). A `mambo verify-chain` tool runs on a daily timer and
before any autonomy decision
([ADR-0007](docs/architecture/adr/ADR-0007-observability.md)).

**Observability: traces, attribution, and audit are one fabric.** Every
stage can emit OpenTelemetry spans (GenAI semantic conventions; OTLP
export is optional config, deferred by default per ADR-0014 §S3); every
model invocation writes an attribution row (tokens, cost,
model, routing-table version); consistency tests join evidence ↔ spans ↔
attribution so the three stories cannot diverge silently. Cost per accepted
outcome is computed from attribution actuals, not estimated
([ADR-0007](docs/architecture/adr/ADR-0007-observability.md),
[ADR-0006](docs/architecture/adr/ADR-0006-model-gateway.md)).

## Repository layout

| Path | Purpose |
|---|---|
| `docs/architecture/` | Reference architecture (+ amendments) and ADRs: the design of record |
| `docs/policies/` | Risk tiers, autonomy ratchet, sampling policy |
| `docs/critiques/` | Verbatim adversarial critique records (rounds 1–10) that froze Phase 0 |
| `docs/tickets/` | Sprint ticket packages: the work orders code-writing models execute |
| `docs/reports/` | Ticket deliverables: spike reports, exit reports, escalations |
| `docs/enterprise-gap-ledger.md` | Every deliberate scope cut vs. the enterprise design, with the scaling path |
| `contracts/` | Versioned JSON Schema envelopes + the invariant test suite: the primary integration boundary |
| `architecture-artifacts/` | Interactive Archify diagrams (JSON sources, HTML viewers, README snapshots) |
| `assets/brand/` | MAMBO brand marks (amber folded-ribbon logo + mono variant) |
| `.agent/` | Versioned skills library (workflow personas consumed by factory stages) |
| `crates/` | Rust workspace: contracts, intake, policy, orchestration, stage-runner, model-gateway, gh, evidence, the `mambo` operator CLI |
| `AGENTS.md` | Bootstrap contract for code-writing model sessions (locked) |
| `.lockedfiles` | T3-locked paths no agent may modify: the machine-readable freeze |

## Design lineage

The architecture derives from a private research corpus (evidence-labeled
requirements, decision candidates, contradictions, and failure modes distilled
from practitioner interviews and Uber's agentic software factory). The corpus
is intentionally untracked; ADRs cite its stable IDs (`SF-DEC-*`, `SF-Q-*`,
`SF-CON-*`) so decisions remain traceable without publishing the sources.
The [ADR index](docs/architecture/adr/) is the record of decisions made on
this project; historical artifacts reference the project's pre-rebrand
working name, explained in [docs/naming-history.md](docs/naming-history.md).

MAMBO is built *by* the protocol it industrializes: its own features are
planned, executed, dispositioned, and published through its own pipeline, with
every verdict and dollar on the evidence chain (audit log — see the
[glossary](docs/glossary.md) for this and other internal terms in plain
language).

## License and contributing

MAMBO is released under the [MIT License](LICENSE). Contributions are
welcome — see the [contributing guide](CONTRIBUTING.md) for ground rules,
the locked-files policy, and the definition-of-done gates every change
must pass.
