# FAB — Reference Architecture

## 1. Executive Summary

- **Purpose:** A governed, evidence-producing software factory that automates
  the SOLO Protocol's planning and execution loops as durable workflows,
  turning qualified intent into draft pull requests with policy-scaled autonomy.
- **Scope (In):** Intake, planning loop, execution loop, policy/risk engine,
  model gateway, agent runtime, two execution planes, evidence store, GitHub
  delivery (draft PRs), metrics.
- **Scope (Out, v1):** Auto-merge (until the ratchet earns it), knowledge
  graph/context fabric, multi-user identity, dashboard (Phase 3), deployment
  orchestration beyond PR creation.
- **Ownership:** Mario Guerra (operator, approver, product owner).
- **Status:** v1.0 — Phase 0 frozen at critique round 10, the first
  zero-material-findings round of ten (the earlier 2026-11-16 freeze was
  rescinded as premature — see `adr/README.md`; critique records in
  `docs/critiques/`). Decided: ADR-0001..0008 (Accepted). Open: dashboard
  surface, second-repo selection, eval-dataset format.

## 2. Requirements

Functional (F) and non-functional (N), all testable:

1. **F1:** Every entry point normalizes to a `request-envelope.v0` instance
   before any workflow starts; invalid envelopes are rejected with a schema error.
2. **F2:** A `plan` request executes architect → critique → revise → happy-gate
   → tickets with bounded remediation loops (`max_loops`), producing a
   versioned planning package artifact + evidence envelope.
3. **F3:** An `implement` request consumes one ticket and produces a draft PR
   authored by the factory's GitHub App, with the evidence envelope rendered as
   a PR comment.
4. **F4:** The happy-gate, review, and security-review stages run with
   evaluator independence `fresh-context` or `different-model`; `none` fails
   JSON Schema validation of the stage contract (enforced by conditional in
   `stage-contract.v0`, not by convention).
5. **F5:** Policy decisions (auto-proceed / sampled / human approval) are
   computed from risk tier × track record per `docs/policies/risk-tiers.md`
   and recorded in evidence with rule id + version.
6. **F6:** All GitHub mutations embed deterministic markers and are performed
   via check-then-act reconciliation under single-writer-per-request
   serialization (GitHub offers no idempotency-key API). Acceptance: a
   fault-injection test that kills the control plane between a GitHub mutation
   and its journal checkpoint recovers with exactly one marked
   branch/PR/comment (ADR-0001).
7. **F7:** Budget exhaustion checkpoints and escalates; it never abandons a
   mutation half-applied without a compensation record (schema home:
   `evidence-envelope.v0` `compensations[]` — stage, mutation ref, action,
   result, timestamp).
8. **N1 (durability):** Control-plane restart loses no accepted request;
   recovery resumes from the last checkpoint. Target: < 60 s for journals
   within the configured retention bound (journal growth is bounded by
   workflow retention settings; the target is validated, not assumed, by the
   week-1 spike's fault-injection test).
9. **N2 (attribution):** 100% of model invocations are recorded with
   request id, stage id, token counts, and an **accounting class** —
   `gateway-metered`, `agent-reconciled`, or `subscription-imputed` (with
   method) per ADR-0006. USD cost is exact for the first two and clearly
   labeled as imputed for the third; imputed cost is never blended into
   metered totals. Per-request `budget_utilization` is computable from
   evidence alone.
10. **N3 (latency):** Gateway overhead p95 < 150 ms per model call, where
    overhead = time from gateway ingress to provider-request egress plus
    response-parse time (excludes provider/network time). This is a design
    budget to be validated by measurement in Phase 1, not a benchmarked claim.
11. **N4 (security):** No user credential ever present in an agent workspace;
    scoped installation tokens TTL ≤ 1 h; secrets never in images, repos, or evidence.
12. **N5 (auditability):** Any PR can be traced to its full evidence envelope
    in one query by request id.

## 3. Visual Overview (C4 Context)

```
            ┌──────────────────────────────────────────────────────┐
            │                      Mario (human)                   │
            │   intent · plan approval (T3) · PR review · sampling │
            └───────┬──────────────────────────────▲───────────────┘
                    │ CLI / ticket / chat          │ draft PR + evidence comment
                    ▼                              │
  ┌─────────────────────────────────────────────────────────────────┐
  │                    FAB (control plane)                 │
  │  intake → policy engine → Restate workflows → stage adapters    │
  │  model gateway · evidence store · attribution (Postgres)        │
  └──────┬──────────────────────┬──────────────────────┬────────────┘
         │ scoped tokens        │ stage dispatch       │ model calls
         ▼                      ▼                      ▼
  ┌─────────────┐   ┌───────────────────────┐   ┌───────────────────┐
  │ GitHub      │   │ Execution planes      │   │ LLM providers     │
  │ (App ident.,│   │ A: Linux containers   │   │ (routed by tier:  │
  │ repos, PRs, │   │ B: local macOS worker │   │ plan/review/      │
  │ checks)     │   │ running CLI agents    │   │ codegen models)   │
  └─────────────┘   └───────────────────────┘   └───────────────────┘
```

Component and sequence diagrams (per-loop, with failure/timeout paths) are
produced with the Phase 1 planning package for the planning loop itself.

## 4. Component Specs

| Component (crate) | Responsibility | State |
|---|---|---|
| `contracts` | Envelope types, schema generation, conformance tests | Stateless |
| `intake` | Entry-point adapters → request envelope; tier classifier | Stateless |
| `policy` | Risk-tier rules, ratchet state, decisions-as-records | Postgres (track record) |
| `orchestration` | Restate workflow handlers for plan/implement; keeps engine idioms out of stage logic (convention, not portability layer — ADR-0001) | Restate journal |
| `stage-runner` | Deterministic adapter: workspace, skill, agent subprocess, verdict parse | Ephemeral workspaces |
| `model-gateway` | Routing table, budget enforcement, attribution | Postgres (attribution) |
| `gh` | GitHub App auth, token minting, marker-based reconciling mutations | Stateless |
| `evidence` | Envelope assembly, tamper-evident store (ADR-0007), PR rendering | Postgres + artifact dir |

## 5. API Contracts

v1 external surface is deliberately small: one authenticated HTTP API
(`POST /requests` accepting a request envelope, `GET /requests/{id}` returning
status + evidence) plus GitHub webhooks. Full OpenAPI emitted from code in
Phase 1; versioning tracks the envelope schema versions.

## 6. Data Model

Entities: Request 1→N Stage 1→N ModelInvocation; Request 1→1 EvidenceEnvelope;
WorkflowType×Tier 1→1 TrackRecord (ratchet state). Artifacts are
content-addressed files referenced by id from evidence. Lifecycle: requests and
evidence are insert-only (enforced by role grants + a factory-wide hash chain
over a gapless serialized counter — chain metadata are store columns, not
envelope fields; ADR-0007); artifacts garbage-collected only for `abandoned`
requests after
90 days.

## 7. Security

Threat model summary (expanded in Phase 1): prompt-injected agent exfiltrating
secrets (mitigation: no secrets in workspaces, egress allowlist, scoped
tokens); **agent reaching control-plane services via localhost lateral
movement — Postgres, Restate admin, proxy admin on the shared host**
(mitigation: authenticated services only, admin surfaces unpublished on the
compose-internal network, evidence-writer credentials never on execution
planes, worker/agent UID split with verified inter-stage janitor resets,
per-user PF default-denying the agent user every loopback and host-local
destination except the scoped model-gateway port and a documented
local-fixture port range — protecting the operator's non-factory local
services too — plus recurring host-config conformance
checks; ADR-0005); agent escaping task scope (mitigation: tier raise on out-of-scope
paths, branch protection, no self-approval); poisoned skill files (mitigation:
skills are T3-gated, content-hashed in evidence); evidence forgery/deletion
(mitigation: insert-only grants, factory-wide hash chain over a gapless
serialized counter; ADR-0007); runaway spend (mitigation: expected-case
admission with budget↔route coherence, per-call input-exact enforcement with
output clamping at the gateway, turn/wall caps, kill switches;
ADR-0006). AuthN/AuthZ per ADR-0004.

## 8. Resilience

Per ADR-0001/0003 and the stage contract's four-class failure taxonomy:
transport failures retry with backoff+jitter (max 5); format failures get a
bounded format-repair re-prompt loop (`max_format_repairs`, counted in
evidence); semantic failures route to `route_on_hold` or the exception queue;
policy denials never retry. Plus budget-reserved recovery, compensation
records for non-transactional mutations, global pause flag, and per-stage
timeouts owned by the orchestrator.

## 9. Observability

Per ADR-0007, three separated data products joined on `request_id`/`stage_id`:
**audit** = the evidence store (tamper-evident insert-only system of record;
any PR → full envelope in one query); **diagnostics** = OpenTelemetry traces (GenAI semantic
conventions; spans carry artifact references, never payloads; 14-day
retention); **economics** = metrics derived from gateway/stage attribution
rows: cost per accepted PR, wasted-cost ratio, cache-hit rate (ADR-0008),
per-stage input tokens by source, acceptance rate, human-touch rate per tier,
gateway p95, stuck-workflow count, budget utilization. Backend: Tempo +
Prometheus + Grafana in the compose stack. Token-efficiency invariants
(ADR-0008): prefix-stable prompt assembly, per-stage tool allowlists,
repo-map-based context, minimum named stage inputs.

## 10. Plan

Phases per README. Milestone gates: **P1 exit** = factory plans one of its own
Phase 2 features end-to-end with evidence; **P2 exit** = merged factory-authored
PR in a real repo with rendered evidence; **P3 exit** = second contrasting repo
+ metrics baseline published. Top risks: Restate Rust SDK maturity (spike in
P1 week 1), CLI-agent output-parsing stability (contract tests + adapter per
agent), Luna/Terra Rust throughput (mitigate with tighter specs; measured, not
assumed), and — **largest in build hours — the verification bill below.**

**The verification bill — enumerated and sequenced.** Eight critique rounds
added named verification and hardening deliverables one justified finding at
a time; nobody summed the column until round 8. Summed: plausibly more
engineering than the stage runner they guard. The ledger, with the gate each
item actually blocks — **nothing here blocks building the features
themselves; each item blocks only the *claim* its feature makes**, and this
sequencing is the de-escalation:

| Gates | Deliverables (sources) |
|---|---|
| **P1 exit** — "evidence-based planning" is claimable | `verify-chain` + daily timer; no-UPDATE/DELETE test; contract↔evidence consistency test; evidence↔span↔attribution + span-id tests (ADR-0007) |
| **First mutating request** (P2 entry) | credential-revocation service + its two checks (ADR-0004) |
| **First rendered PR comment** (P2) | evidence renderer + hostile-string fixtures (ADR-0007) |
| **First ratchet promotion** (≥30 outcomes, so well after P2) | evaluator-independence test (risk-tiers precondition consumes it) |
| **Plane-B registration** (not any phase; first Xcode stage) | the entire plane-B stack: UID split, janitor, PF anchor + listener-first probes, enablement gate, infra drift detection, hostile-collection fixtures (ADR-0005) |

The contracts test suite (`contracts/tests/`: schema invariants +
cross-document policy consistency, 64 checks) is the only verification
machinery that exists today; everything above is unbuilt and stays visible
here rather than scattered across ADR prose.

## 11. Cross-Boundary Impact Analysis

Contract changes (`contracts/schemas/*`) are T3 and propagate to: Rust
`contracts` crate (conformance CI), PR evidence renderer, policy engine
consumers, and any published blog collateral quoting schemas. ADR-0001's port
boundary confines orchestrator substitution to `orchestration` adapters.

## 12. Amendments

Frozen at v1.0; per the freeze discipline (`adr/README.md`), material
changes land here as dated amendments — never as in-place edits to the
sections above.

### A1 — 2026-11-17 — Planning-loop topology and critique independence

Operator-directed (T3). Two clarifications to F2/F4, prompted by an
architecture-diagram review that read F2's "bounded remediation loops" as
a single critique pass:

1. **Revised plans always return to critique.** The remediation loop is
   architect → critique → (revise → critique)×N → happy-gate → tickets.
   There is no revise → happy-gate edge: happy-gate is entered only on a
   critique GO, and a happy-gate HOLD re-enters at revise, whose output
   returns to critique. Each gate's `max_loops` bounds its own
   re-entries; exhaustion escalates. Phase 0's own history is the
   rationale: the freeze took ten critique rounds, and a single-pass
   critique guards against neither under-hardening nor gold-plating.
2. **Critique joins the independence requirement.** F4's schema-enforced
   evaluator-independence floor (happy-gate, review, security-review) is
   unchanged; the critique stage *contract* must additionally declare
   `independence: "different-model"` with a route class disjoint from
   architect/revise, asserted by the stage-contract conformance test
   (SF-1-16). The architect never critiques its own plan.

No schema changes: the loop was already representable (`stages` is an
append-ordered array keyed by `stage_id`; `max_loops` is defined as the
bound on remediation loops through `route_on_hold`; independence beyond
the schema floor is a contract-level declaration).

### A2 — 2026-11-17 — Rename: SOLO Factory → FAB (Factory for Agentic Builds)

Operator-directed (T3). The system is renamed **FAB — Factory for Agentic
Builds**. "SOLO" (single-operator loop orchestration) described the
protocol's single-operator origins; the factory model it grew into no
longer fits that name. The fab metaphor is load-bearing, not decorative:
lot traceability ↔ hash-chained evidence envelopes, yield management ↔
cost-per-accepted-outcome, versioned process nodes ↔ audit-visible
routing-table bumps, cleanroom discipline ↔ locked files and frozen
contracts.

Editorial substitutions applied repo-wide in one commit under this
amendment (no per-document amendments): document titles and prose;
schema `$id` hosts (`solofactory.dev` → `software-fab.dev` — opaque
identifiers, no semantic change, validated by the full suite); the CLI
crate (`solo-cli` → `fab-cli`) and binary (`solo` → `fab`), including
ticket references; plane-B unix principals (`solo-factory` →
`fab-factory`, `solo-worker` → `fab-worker`; unbuilt, Phase 2+); the
GitHub App name; the ADR-0001 idempotency-marker prefix; the contract
test-suite package name; diagram titles.

Exempt from substitution: `docs/critiques/*` (verbatim historical
records — they critiqued a system then named SOLO Factory); references
to the **SOLO Protocol** (the operator's prior manual protocol, which
keeps its name as lineage).

### A3 — 2026-12-13 — Orchestration engine replaced; diagnostics plane deferred (ADR-0014)

Operator-directed (T3). Two material changes after two production program
runs, recorded in full in ADR-0014:

1. **§4/§8 orchestration substrate.** Restate is replaced by a Postgres
   run-state projection plus a single resume loop, entered through the
   `orchestration` port boundary §11 already reserves for orchestrator
   substitution (ADR-0001 is superseded, not rewritten). The N1 recovery
   requirement (§8) is unchanged in meaning — control-plane restart loses
   no accepted request — and is re-validated under the new engine by the
   same fault-injection acceptance framing before cutover. Exactly-once
   workflow starts move from ingress dedup to intake's durable admission
   write. Idempotent side effects (completion reuse keyed on request,
   stage, and attempt) bound the worst case per crash to one stage's
   re-spend.
2. **§9 diagnostics plane.** The OpenTelemetry trace plane (and its
   Tempo/Jaeger backend) is deferred until a workload demonstrably needs
   it: across every production incident to date it was consulted zero
   times, while the audit plane (evidence store) and economics plane
   (attribution rows) resolved all of them. §9's "three separated data
   products" reads as two live (audit, economics) and one deferred
   (diagnostics); OTLP export remains compiled in behind optional
   configuration so reinstatement is config-only. The audit and economics
   planes are untouched.
