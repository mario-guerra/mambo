# MAMBO pipeline overview — a new engineer's guide

This document explains how MAMBO works end to end, stage by stage. It is
written for an engineer who is new to the project (or new to the industry)
and wants a working mental model before diving into the code. It covers
*what each stage does and why* — not implementation details. For those, each
section links to the source of record.

**Suggested companions:** the [glossary](./glossary.md) for terminology,
the [field guide](./software-factory-field-guide.md) for lessons learned,
and the [reference architecture](./architecture/reference-architecture.md)
for the full design.

**Contents**

1. [The big picture](#1-the-big-picture)
2. [Vocabulary you need first](#2-vocabulary-you-need-first)
3. [Entry: tickets and epics](#3-entry-tickets-and-epics)
4. [Stage: intake and admission](#4-stage-intake-and-admission)
5. [Stage: the planning loop](#5-stage-the-planning-loop)
6. [Stage: plan approval](#6-stage-plan-approval)
7. [Stage: execution](#7-stage-execution)
8. [Stage: publish](#8-stage-publish)
9. [Stage: merge](#9-stage-merge)
10. [The cross-cutting machinery](#10-the-cross-cutting-machinery)
11. [Correctness machinery: contracts, invariants, and formal models](#11-correctness-machinery-contracts-invariants-and-formal-models)
12. [The skills library and agent harnesses](#12-the-skills-library-and-agent-harnesses)
13. [When things go wrong: escalation](#13-when-things-go-wrong-escalation)
14. [Operating and maintaining the factory](#14-operating-and-maintaining-the-factory)
15. [Walkthrough: one ticket, end to end](#15-walkthrough-one-ticket-end-to-end)
16. [The one-paragraph summary](#16-the-one-paragraph-summary)

---

## 1. The big picture

MAMBO is an **AI software factory**: a pipeline that takes a written work
request (a *ticket*), uses AI models to plan and implement it, verifies the
result with independent checks, and publishes it as a reviewable git branch
or pull request — recording cryptographic proof of every step along the way.

The core thesis is simple:

> **Every AI agent is assumed fallible.** Trust is never granted to a model;
> it is earned by evidence, per change, every time.

That thesis shapes everything:

- Every **probabilistic step** (a model making a judgment) runs inside a
  **deterministic envelope**: typed contracts, budgets, bounded retries, and
  a defined failure path.
- Every decision, verdict, and dollar spent is appended to a **hash-chained
  evidence log** that can be verified end to end (`mambo verify-chain`).
- When anything is uncertain, the factory **fails closed**: it stops, parks
  the work, and escalates to a human rather than guessing.

### The pipeline in one diagram

```mermaid
flowchart LR
    T[Ticket or Epic] --> I[Intake &<br/>Admission]
    I --> P[Planning Loop<br/>plan → critique → revise]
    P --> A[Plan Approval<br/>human, digest-bound]
    A --> E[Execution<br/>code → verify → review → fix → test]
    E --> PB[Publish<br/>scans + guards]
    PB --> M[Merge Engine<br/>evidence bar]
    M --> D[Merged change +<br/>evidence envelope]
```

Each arrow is a gate: work only moves forward when the previous stage has
produced a verifiable artifact and a recorded verdict.

MAMBO is built *by* the pipeline it implements — its own features are
planned, executed, and published through itself, and the [products/](../products)
directory holds externally-facing software it has built (with human fixes
recorded honestly in each product's README).

---

## 2. Vocabulary you need first

| Term | Plain meaning |
|---|---|
| **Ticket** | A structured Markdown spec: what to build, what "done" means, what's out of bounds. The factory's input contract. |
| **Stage** | One bounded step of the pipeline, run either by one model invocation or by deterministic (non-AI) code. |
| **Member** | One sub-task of a plan, executed by a sandboxed agent. A plan decomposes into one or more members. |
| **GO / HOLD** | The typed verdict an evaluator stage must emit: proceed, or stop with named defects. |
| **Digest** | A SHA-256 hash identifying an artifact's exact content. If one byte changes, the digest changes. |
| **Evidence chain** | An append-only, hash-chained database log of every decision, verdict, approval, and cost. The audit log. |
| **CAS** | Content-addressed store: artifacts keyed by the hash of their own bytes. The chain stores the hash; the CAS stores the content. |
| **Risk tier (T0–T3)** | How dangerous a change is, computed from the file paths it touches. T3 (policies, schemas, CI, locked files) always requires a human. |
| **Fail closed** | When a check cannot positively verify something, it refuses — it never assumes the best. |
| **Escalation** | A stage that hits something unresolvable stops and files a request for a human ruling instead of guessing. |

---

## 3. Entry: tickets and epics

Work enters through one of two front doors:

- **Direct ticket** — a single, self-contained work item
  (`mambo submit docs/tickets/<phase>/<TICKET>.md`). This is the common path.
- **Epic / program** — a larger goal that must first be broken down. The
  *program layer* runs its own mini-pipeline before any code work starts:

  1. **PM stage** — a model turns the epic into a requirements document
     (PRD), which goes through its own critique/revise loop plus a
     deterministic **PRD lint**.
  2. **Gate P** — a human ratifies the PRD.
  3. **Architecture stage** — a model produces a component design, which
     is then **formally verified** (see
     [§11](#11-correctness-machinery-contracts-invariants-and-formal-models):
     the design's declared invariants are model-checked with TLA+, and a
     counterexample sends the design back to revise).
  4. **Decomposition** — the verified design is split into a
     dependency-ordered ticket DAG.
  5. **Gate D** — the ticket plan is machine-validated and a human
     ratifies it (the ratified package co-publishes the architect's spec
     and folds any standing operator rulings into the tickets).

  After Gate D, the **program dispatch driver** pushes each ticket through
  the same planning → execution → publish → merge pipeline described
  below *autonomously*, in dependency order — the operator's remaining
  touchpoints are the gates the policy demands, plus anything that
  escalates. (See [ADR-0012](./architecture/adr/ADR-0012-program-layer.md).)

Before a single model token is spent, a **deterministic offline linter**
(`mambo ticket lint`) checks the ticket against its contract: required
sections, acceptance criteria, declared target paths, scope boundaries.
Malformed work is refused for free — spec defects discovered later cost real
planning money.

---

## 4. Stage: intake and admission

**Purpose:** turn a ticket into a *qualified request* — one with a known
risk tier, budget, and identity — and durably admit it.

What happens on `mambo submit`:

1. The ticket is validated and its canonical form is **hashed** (so the
   evidence later refers to exactly this version of the spec).
2. A **risk tier** is assigned from the ticket's declared target paths by a
   deterministic classifier. No declared paths? It fails closed to **T3**,
   the strictest tier. The tier may be *raised* later but never lowered.
3. A **budget** is derived (defaults from `config/routing.v2.toml`) and
   reserved against a factory-wide daily spending ceiling.
4. Everything is wrapped in a versioned **request envelope** (the schema in
   [contracts/](../contracts/README.md)): who wants what, under what
   authority, with what budget and constraints.
5. Admission records the request durably and starts the planning workflow.

**Key crates:** `crates/intake`, `crates/policy`, `crates/mambo-cli`.
**Policy of record:** [risk-tiers.md](./policies/risk-tiers.md).

---

## 5. Stage: the planning loop

**Purpose:** turn the ticket into a *converged plan* — one that an
independent evaluator model has affirmatively approved.

This is the heart of the factory and its most carefully engineered loop.
The sequence:

```mermaid
flowchart TD
    IC[intake-classify] --> CS[context-snapshot<br/><i>deterministic</i>]
    CS --> PR[product<br/><i>model: completeness check</i>]
    PR -->|GO: product-brief| AR[architect<br/><i>model: writes plan.v1</i>]
    PR -->|HOLD| CL([Terminal: needs<br/>clarification — amend<br/>ticket and resubmit])
    AR --> CR[critique<br/><i>stronger, different model</i>]
    CR -->|HOLD: defects| RV[revise<br/><i>model: fixes plan</i>]
    RV --> CR
    CR -->|GO| HG[happy-gate<br/><i>independent final check</i>]
    HG -->|HOLD| RV
    HG -->|GO| TK[tickets<br/><i>model: decompose into members</i>]
    TK --> ML[member lint<br/><i>deterministic</i>]
    ML -->|pass| OUT([Converged plan +<br/>member DAG])
    ML -->|fail| ESC([Escalate to human])
    CR -. loop exhausted .-> ESC
    HG -. loop exhausted .-> ESC
```

Stage by stage:

| Stage | Who runs it | What it does |
|---|---|---|
| **intake-classify** | deterministic + model | Classifies the request and applies policy. |
| **context-snapshot** | deterministic | Builds what the planner is *allowed to see*: a two-tier repository map (`repomap.v2` — every file listed, full symbols only under declared target paths) plus the verbatim contents of the ticket's target files (`source-context.v1`). Planners never get a live checkout. |
| **product** | model (GO/HOLD) | Reviews the ticket for product completeness: users, success criteria, scope, non-goals. A HOLD is *terminal*: the run ends as "needs clarification" and the submitter amends the ticket. Garbage in, stopped at the door. |
| **architect** | model (standard tier) | Writes the initial plan (`plan.v1`). |
| **critique** | model (**strong tier, provably different model**) | Adversarial review. Only *material* defects — findings that would fail an acceptance criterion or force rework — justify a HOLD; style preferences are non-blocking advisories. GO is *required* when no material defects remain. |
| **revise** | model (standard tier) | Fixes the plan per the critique's defect list. A revised plan **always returns to critique** — there is no shortcut to the gate. |
| **happy-gate** | model (strong tier, independent) | Final independent go/no-go on the converged plan. |
| **tickets** | model | Decomposes the approved plan into **members** with a dependency order (a DAG). |
| **member lint** | deterministic | Enforces the *commit-only rule*: every member must be completable purely by committing files. Members that demand human-held artifacts or read-only "discovery" work are rejected at planning time, before execution money is spent. |

Two design points worth internalizing:

- **Evaluator independence.** The critique and happy-gate stages must run on
  a model *disjoint* from the one that wrote the plan. A model grading its
  own homework is not evidence.
- **Bounded loops.** Critique and happy-gate each allow at most a few
  re-entries (critique `max_loops: 5`, happy-gate `max_loops: 3`).
  Exhaustion doesn't retry forever — it escalates to a human with the
  final defect list attached.

**Key crates:** `crates/orchestration`, `crates/stage-runner`,
`crates/context-snapshot`. **Contracts:** [contracts/stages/](../contracts/stages/README.md).

---

## 6. Stage: plan approval

**Purpose:** a human ratifies the converged plan before any code is written.

`mambo approve plan` is **digest-bound and single-consumption**:

- The approval names the SHA-256 digest of the *exact* plan artifact. If the
  plan changes by one byte afterward, the approval no longer applies — it
  cannot be quietly reused for a different plan.
- The approval is consumed atomically, once. Replays only succeed for the
  same workflow and the same digest.

This is a recurring pattern in MAMBO: *authority is always bound to content
hashes*, never to names or IDs that could be re-pointed.

**Rejections hill-climb instead of starting over.** When an operator
*rejects* a converged plan, the next attempt is not a blind fresh retry:
the rejection arms a **revision take** that resumes from the rejected
take's context, with a *revision-basis* document framing the operator's
rejection honestly, so the planner improves on the prior attempt rather
than re-deriving it from scratch. Two consecutive revision-armed
rejections plateau back to a fresh take — hill-climbing stops when it
stops helping.

**Key crate:** `crates/approvals`.

---

## 7. Stage: execution

**Purpose:** turn the approved plan into verified code, one member at a time.

`mambo execute <planning-request-id>` dispatches members in dependency
order from the ticket DAG. Each member starts from the **pinned base** — the
exact git commit the request was admitted against — and must produce at
least one commit beyond it.

In **program runs**, the dispatch driver does this autonomously: it
progresses tickets within a member without operator intervention,
**re-pins later tickets atop the lineage's newest merge commit** (so each
ticket builds on what actually landed, not a stale base), and narrates
every derived action on the program's evidence chain *before* performing
it — so a crash between narration and submission converges instead of
double-running. Completed stages are **reused on re-dispatch** (idempotent
side effects), so a crash or retry never re-buys work that already
finished.

### The member loop

```mermaid
flowchart TD
    C[code<br/><i>builder agent in sandbox</i>] --> V[verify<br/><i>deterministic: fmt, clippy, test</i>]
    V -->|pass| R[review<br/><i>independent reviewer model</i>]
    V -->|fail| V2{retries left?}
    V2 -->|yes| F
    V2 -->|no| ESC([Escalate])
    R -->|GO| T[test<br/><i>deterministic test commands</i>]
    R -->|HOLD: findings| F[fix<br/><i>builder agent addresses findings</i>]
    F --> V
    T -->|pass| OUT([Result tree archived,<br/>digest recorded])
    T -->|fail, retries left| F
    T -->|exhausted| ESC
    R -. HOLD loop exhausted .-> ESC
```

| Stage | Who runs it | What it does |
|---|---|---|
| **code** | builder agent (sandboxed) | Implements the member from the ticket and pinned workspace. *Report-only*: it never approves its own result. |
| **verify** | deterministic | Runs the repo's pre-resolved verification profile (for this repo: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` — see `config/verification-profiles.v1.toml`). No model chooses or edits these commands. |
| **review** | independent reviewer model | Examines the candidate change. GO advances; HOLD routes findings to fix. Configured to use a *different model* than the builder. Finding citations are **grounded against the actual workload tree** — a "finding" that cites code that isn't there is demoted as a phantom rather than blocking the member. |
| **fix** | builder agent (sandboxed) | Addresses review findings (supplied by digest), then returns through verify and review. A **re-review receives the prior findings and the fix diff**, so it judges whether the findings were addressed instead of re-reviewing from scratch. Bounded retries; exhaustion escalates. |
| **test** | deterministic | Runs the registered test-command list (`config/test-commands.v2.toml`) in order. All must pass. |

On success, the tested `HEAD` is archived as a **result tree** (`result-tree.v1`)
identified by its digest — the immutable thing every later stage refers to.

### The sandbox

Agents are untrusted, so they run in isolation:

- **Plane A (default, Linux):** each stage runs in an **ephemeral container**
  from a pinned image with a fresh workspace. Containers have *no direct
  internet access*; the only egress is a forward proxy enforcing a per-stage
  **domain allowlist**, and every denial is logged as a policy event.
- **Plane B (macOS):** a registered local worker for workloads that truly
  need macOS (Xcode/iOS), with a two-UID split between the supervising
  worker and the sandboxed agent, and a janitor that resets state between
  stages.

No secrets live in workspaces. Model calls go only through the metered
gateway with per-stage ephemeral credentials.
(See [ADR-0005](./architecture/adr/ADR-0005-execution-planes.md).)

**Key crates:** `crates/orchestration` (execution machine),
`crates/stage-runner`, `crates/sandbox`, `crates/artifact-store`.

---

## 8. Stage: publish

**Purpose:** turn a verified result tree into something a human can review —
without letting anything dangerous slip through.

`mambo publish <execution-request-id>` first checks the request's terminal
evidence (accepted outcome, bound result-tree digest, passing test stage),
then runs **fail-closed admission guards** on the host:

| Guard | What it refuses |
|---|---|
| **Secret scan** (pinned `gitleaks`) | Any credential-like content in the added/modified files. |
| **Dependency advisories** (pinned `cargo-deny` + pinned RustSec advisory DB) | Known-vulnerable dependencies whenever the delta touches `Cargo.toml`/`Cargo.lock`. |
| **Locked-files check** | Changes to `.lockedfiles` paths (policies, ADRs, skills, CI) outside human-approved T3 handling. |
| **Test-integrity guards** | Deleting or weakening tests without declaring it. |

"Fail closed" is literal: if a scanner binary is missing, the wrong version,
or fails to run, publication **refuses** — a guard that can't verify can't
approve.

The destination is then either:

- a **local review branch** pushed to an operator-configured repo (the
  default, zero-GitHub golden path), or
- `--target github`: a **draft pull request** created by the factory's
  GitHub App identity, with the **evidence envelope** posted on the PR so a
  reviewer can see exactly what ran, what was checked, and what it cost.

**Two invocation lanes, one pipeline.** Publish (and the merge below) can
be invoked by the operator verbs, or **autonomously by program dispatch**
through the `crates/delivery` layer. Delivery deliberately owns no
policy: it composes the same `gh::publish` pipeline (scanners included)
and the same merge engine, with the same prerequisites — whole-chain
verification first, pinned identity policy, pinned scanner config — so an
autonomous invocation writes *the identical durable records* a human
invocation writes, and nothing in the autonomous lane can relax a bar.
The lane is off unless the operator configures the publication target
(`MAMBO_LOCAL_PUBLISH_REPO`).

**Key crates:** `crates/gh` (`scan.rs`, `publish.rs`, `admission.rs`),
`crates/delivery`.

---

## 9. Stage: merge

**Purpose:** decide whether the published change may land — based on
evidence, not vibes.

The **merge engine** evaluates an operator-authored **merge bar** per
workflow × risk tier (`config/merge-bars.v1.toml`). Predicates can require:

- accepted terminal outcome, bound result-tree digest, passing tests/review;
- the reviewer model being independent of the builder model;
- budget compliance and no unresolved policy exceptions;
- a verified evidence chain;
- a tested **rollback reference** — no merge without a proven revert path.

If any predicate fails, the change **parks** for a human with named reasons.

Each bar cell carries an **autonomy word**:

- **`sampled`** (current posture for T0–T2): when every predicate clears,
  the merge proceeds — autonomously in program runs — but under the
  permanent **≥10% human post-merge sampling floor** and merge tripwires.
- **`mandatory`** (T3, hard-pinned in code): a human reviews every time,
  enforced additionally by GitHub branch protection — the App cannot
  approve its own PRs.
- **`auto`** (unconditional) is deliberately *unspelled* in the config:
  the engine refuses it until a trailing track-record window justifies it,
  revert automation exists, and an operator edits the file.

Autonomy grows only through the **ratchet**: a measured track record of
verified outcomes can loosen approval per tier, via an explicit human
policy edit — and defects or reverts demote it. The 10% sampling floor is
permanent.

**Humans merging by hand is fine too.** If an operator merges a published
branch through the normal git workflow, the engine doesn't refuse on base
drift — it **adopts** the merge: it verifies ancestry and per-path content
fidelity against the published result tree, then records the operator's
merge commit as the merge record, so program dispatch keeps flowing.

**Key crates:** `crates/merge`.
**Design:** [ADR-0011](./architecture/adr/ADR-0011-merge-policy-engine.md),
[risk-tiers.md](./policies/risk-tiers.md).

---

## 10. The cross-cutting machinery

These systems run underneath every stage.

### The run engine (Postgres state machine + resume loop)

All workflows are driven by **`mambo-engine`**, a single host process
built from `crates/orchestration`
([ADR-0014](./architecture/adr/ADR-0014-pipeline-simplification.md) §S2).
Durability is deliberately simple:

- The **evidence chain remains the system of record.** A **run-state
  table** in Postgres (`crates/run-state`) is just a *projection* — one
  row per workflow run — that makes "what's in flight?" queryable without
  replaying the chain. Its crash-safety contract: a row only advances
  *after* the durable writes it summarizes, so a stale `in_flight` row
  causes a safe re-entry, never lost work and never an invisible
  completion.
- A **resume loop** scans for in-flight runs at startup and on a poll
  interval and re-enters each run's next stage. **Idempotency keys** make
  re-entry safe, and a **completion cache** makes it cheap: a
  re-dispatched stage whose result was already recorded recalls the
  recorded completion instead of re-buying the model call. Worst case per
  crash is one stage's re-spend — bounded money, not lost work.
- **Intake enqueues directly**, atomically with its durable admission
  write — exactly-once workflow starts come from that write, not from a
  separate ingress hop.

Orchestration state is debuggable with the same tool as everything else:
`psql` against the factory database.

> **History note:** v1 ran on [Restate](./architecture/adr/ADR-0001-durable-orchestration-restate.md),
> a durable-execution engine. ADR-0014 retired it after two production
> program runs showed the workload (sequential, human-paced, one machine)
> never exercised its guarantees, while its plumbing caused the worst
> incidents. The evidence chain was already the durable truth; the engine
> above replaces the journal with a projection plus resume loop. You'll
> still see Restate referenced in older tickets and reports.

The division of labor is unchanged and strict: deterministic orchestration
code owns *ordering, routing, bounds, and evidence recording*; model
stages own only *judgment*.

### Model gateway

Every model API call in the factory flows through one proxy
(`crates/model-gateway`, [ADR-0006](./architecture/adr/ADR-0006-model-gateway.md)):

- **Routing:** a versioned table (`config/routing.v2.toml`) maps each stage
  to a provider/model/price. Unknown routes fail closed. Evaluator stages
  route to a model tier disjoint from the generator's.
- **Budgets:** before a stage runs, its expected cost is **reserved**
  against a daily spending ceiling; actual usage is **attributed**
  per-call (tokens, cost, model, routing-table version); at stage end,
  unused reservation is **settled** (released). Exceeding the ceiling
  blocks new admissions.

```mermaid
sequenceDiagram
    participant S as Stage
    participant G as Model Gateway
    participant L as Ledger
    S->>G: start stage
    G->>L: reserve expected cost vs daily ceiling
    S->>G: model call(s)
    G->>L: attribute actual tokens + cost
    S->>G: stage complete
    G->>L: settle — release unused reservation
```

- **Token efficiency** ([ADR-0008](./architecture/adr/ADR-0008-token-efficiency.md)):
  prompts are assembled *prefix-stable* (static content first) so provider
  prompt-caching actually hits; stages get narrow tool allowlists instead
  of a global catalog; context comes from the repo map with targeted line
  fetches, never whole-file dumps by default. Provider-reported cached
  tokens are tracked, so cache-hit rate is a measured metric, not a hope.

### Evidence chain and CAS

Every request produces one **evidence envelope**: stages run, verdicts,
model invocations, costs, policy decisions, outcome. Envelopes append to a
Postgres store where each row embeds the **hash of the previous row** — a
hash chain, like git history for operational events. The writer database
role *cannot* UPDATE or DELETE (grant-level immutability, conformance-
tested). `mambo verify-chain` recomputes the chain end to end, on a daily
timer and before any autonomy decision.

Artifacts (plans, repo maps, result trees) live in the **CAS**
(`crates/artifact-store`), keyed by the SHA-256 of their own bytes. The
chain stores digests; the CAS stores content; together every input and
output is replayable and tamper-evident.

### Policy engine

`crates/policy` turns [risk-tiers.md](./policies/risk-tiers.md) into code:
deterministic tier classification from paths, fail-closed defaults,
decisions recorded as evidence, and the ratchet/sampling rules above.
Policy is *data*, versioned and reviewed — no workflow hardcodes "a human
must approve this."

### Identity

The factory authenticates to GitHub as a **GitHub App** (a machine
principal — never a person's credentials), installed per repository with
minimum permissions. Stage adapters mint **installation tokens scoped to
the single repo** in the request, and actively revoke them at stage end; a
failed revocation is a paged security event.
([ADR-0004](./architecture/adr/ADR-0004-identity-github-app.md))

### Observability

Two **live** data products, joined on request/stage IDs
([ADR-0007](./architecture/adr/ADR-0007-observability.md), as amended by
[ADR-0014](./architecture/adr/ADR-0014-pipeline-simplification.md) §S3):

- **Audit** — the evidence store (system of record);
- **Economics** — attribution-derived metrics: cost per accepted outcome,
  wasted-cost ratio, acceptance rate, human-touch rate per tier.

A third product, **diagnostics** (OpenTelemetry traces), is *deferred*:
the Jaeger/OTel-collector containers ran for weeks and were consulted in
zero incidents — every investigation went through the evidence chain,
Postgres, and engine logs — so ADR-0014 cut them. OTLP export stays
compiled in and reactivates via config (`MAMBO_OTLP_ENDPOINT`) if a
workload ever needs it.

Consistency tests (`crates/consistency`) join evidence ↔ attribution (and
spans, when tracing is enabled) so the stories cannot silently diverge.

---

## 11. Correctness machinery: contracts, invariants, and formal models

Most systems document their invariants in prose and hope. MAMBO encodes
them in *checkable* form, at three layers. If you maintain this codebase,
you will interact with all three.

```mermaid
flowchart TD
    subgraph L1 ["Layer 1 — Schema invariants (data shape)"]
        S1[JSON Schemas with normative<br/>if/then conditionals]
        S2[Invariant test suite:<br/>positive + negative instances]
    end
    subgraph L2 ["Layer 2 — Runtime validators (every run)"]
        R1[Terminal-envelope validators,<br/>member lint, admission guards]
    end
    subgraph L3 ["Layer 3 — Formal models (state machines)"]
        F1[TLA+ spec checked by<br/>TLC / tla-checker]
        F2[Stateright twin model<br/>runs in cargo test]
        F1 <-->|state-count parity<br/>80 states, depth 12| F2
    end
    S1 --- R1
    R1 --- F2
```

### Layer 1: schema invariants

The JSON Schemas in [contracts/](../contracts/README.md) are not just
documentation of field shapes. Their `allOf`/`if`/`then` conditionals
encode **governance rules as validation**: a probabilistic stage *must*
carry a skill, route, allowlist, and cost budget; an evaluator stage may
*never* declare independence `none`; an `accepted` outcome *requires* a
recorded acceptance basis; budget overshoot *requires* a recorded policy
exception. An instance violating any of these **fails validation** — there
is no "valid but non-compliant" state.

Every one of those invariants is proven by paired **positive and negative
test instances** in `contracts/tests/schema-invariants.test.mjs` (a
negative instance is a deliberately-broken document the schema must
reject — proving the rule actually bites). A second suite,
`policy-consistency.test.mjs`, machine-checks that `.lockedfiles` and
[risk-tiers.md](./policies/risk-tiers.md) agree. Dependencies are
exact-pinned (`npm ci` with a committed lockfile) so a validator upgrade
can never silently change what these T3-locked schemas accept.

Run it: `cd contracts/tests && npm ci && npm test`. This is the required
verification for **any** contracts change.

### Layer 2: runtime validators

Deterministic Rust code re-checks invariants on every live run,
independently of the models: the terminal-envelope validator in the
decomposition machine (e.g. "the first tickets stage must immediately
follow a critique GO", "revise must be followed by critique"), the
commit-only member lint, the publish admission guards, and the merge-bar
predicates. These are the invariants' *enforcement* at runtime; the
schemas are their enforcement at the data boundary.

### Layer 3: formal models (TLA+ and Stateright)

The most intricate state machine in the factory — the **Gate-D
decomposition machine** (`crates/orchestration/src/decomposition.rs`),
which drives the planning loop to a terminal outcome, including its
single-retry rule and crash-replay semantics — is formally modeled twice:

- **`specs/tla/GateD.tla`** is a [TLA+](https://lamport.azurewebsites.net/tla/tla.html)
  specification: a mathematical model of the machine's states and
  transitions. A model checker *exhaustively explores every reachable
  state* (unlike tests, which only visit the states you thought of) and
  proves properties like:

  | Property | What it guarantees |
  |---|---|
  | `PendingOnlyFromWellFormedPass` | No corrupted Gate-D outcome can ever reach the "awaiting ratification" state. |
  | `SingleRetry` | At most one durable retry of the tickets stage — never a retry loop. |
  | `MachineTerminalTable` | Every reachable terminal state pairs its history with exactly its specified outcome. |
  | `Termination` (liveness) | Every run eventually reaches a terminal state — no run can hang forever. |

  Run it with `make tla` from `crates/`. The default checker is the
  pure-Rust `tla-checker` (no Java needed); the classic TLC checker
  remains available as a cross-check (`TLA_CHECK_RUNNER=tlc`). Neither is
  a crate dependency — `scripts/tla-check.sh` installs the pinned,
  checksum-verified tool on demand.

- **`specs/tla/REFINEMENT.md`** is the *refinement map*: a hand-maintained
  table tying every TLA+ variable, action, and operator to the exact Rust
  symbol (file and line) it abstracts. **If you change
  `decomposition.rs`, you must re-check this map and re-run the spec.**

- **The Stateright twin** (`crates/orchestration/tests/gate_d_stateright.rs`)
  closes the gap the refinement map can't: it is a model-checking test,
  written with the [Stateright](https://crates.io/crates/stateright)
  crate, whose explored states are produced by the **real production
  `DecompositionMachine`** driven through its public API. It checks the
  implementation-level analog of every TLA+ property *and asserts
  distinct-state parity with the TLA+ run* (80 states, depth 12). Because
  it runs in `cargo test --workspace`, a behavioral change to the machine
  fails the build immediately — the formal model cannot silently rot.

  > **Maintenance rule:** if the TLA+ state count and the Stateright state
  > count ever diverge, the two layers have stopped modeling the same
  > machine. Re-derive the refinement map before changing either.

### Design verify: formal checking of *new* designs

Formal methods aren't only applied to the factory's own machinery — they
are a **pipeline stage** in the program path. Between architecture
acceptance and decomposition (`crates/orchestration/src/design_verify.rs`):

1. The architecture stage's model declares, per component, whether a
   formal spec is required, and *writes the TLA+ spec itself* as part of
   the design (the design manifest).
2. A deterministic step — no model involved — runs the pinned,
   SHA-256-verified TLC toolchain (`scripts/design-verify.sh`) against
   each required spec.
3. Three outcomes, all recorded as `design-verify-report.v1` evidence:
   - **PASS** — every required spec checked clean; the transcript digests
     ride into Gate D so ratification visibly includes design evidence.
   - **FAIL** — the checker found a counterexample: a concrete sequence of
     steps that violates a declared invariant. The verbatim trace is
     threaded into the architecture **revise loop** as input — the model
     gets to see exactly how its design breaks, and tries again (bounded
     by the usual loop budget; exhaustion escalates).
   - **SKIP** — no component requires the formal layer; every component's
     justification is recorded and no checker runs.

The trust model mirrors the rest of the factory: *a model may write the
spec, but only a deterministic checker decides whether it holds.*

### Mutation testing

Passing tests prove little if the tests are weak. The verify stage design
includes **scoped mutation testing** (`cargo-mutants`-based,
[MAMBO-3-51](./tickets/phase-3/MAMBO-3-51-mutation-testing.md)): deliberately
injecting small bugs ("mutants") into the delivered code paths and
checking that the test suite catches them. A surviving mutant — a bug the
tests didn't notice — is reported as a named finding. It is scoped to the
member's deliverable paths with a strict wall-time budget, not a
workspace-wide score. The TLA+/Stateright properties above were themselves
validated this way: specific invariants are documented as "mutation
targets" that fail if the code they protect is reverted.

---

## 12. The skills library and agent harnesses

Models in MAMBO don't receive ad-hoc prompts. Every probabilistic stage
runs with a **skill**: a versioned Markdown persona/instruction file from
[.agent/workflows/](../.agent/workflows) — `architect.md`, `critique.md`,
`revise.md`, `happy.md`, `product.md`, `pm.md`, `tickets.md`,
`stage-code.md`, `stage-review.md`, `stage-fix.md`, and the interactive
`draft-ticket.md`.

Three properties make skills safe to depend on
([ADR-0003](./architecture/adr/ADR-0003-agent-runtime-subprocess-skills.md)):

- **Content-hash pinning.** Stage contracts reference skills by their
  SHA-256 content hash, and the hash is recorded in evidence. You can
  always prove *exactly which instructions* a model ran with — and a
  tampered skill file simply doesn't match its pin.
- **T3-locked.** Skill files are on the `.lockedfiles` list. No agent may
  modify them; changing a skill is a human-approved T3 action (a poisoned
  skill file is a prompt-injection vector into every future run).
- **Materialized into the sandbox.** The stage runner copies the skill
  plus *only the contract-named inputs* into the agent's isolated
  workspace. The agent subprocess sees nothing else: no ambient repo
  access, no extra context, no secrets. Its output is parsed as a typed
  verdict — free-text that doesn't parse is a format failure with a
  bounded repair loop.

Separately, `config/harness.v1.toml` pins **which agent harness** (which
CLI coding agent) runs each execution stage — e.g. `code`/`fix` on one
vendor's agent, `review` defaulting to a different vendor's. This extends
evaluator independence down to the harness level: the reviewer is a
different model *and* a different agent runtime than the builder. Unknown
stage or harness values are refused (fail closed, as always).

---

## 13. When things go wrong: escalation

The factory never guesses its way past doubt. Failures are typed and each
class has a defined path:

| Failure class | Behavior |
|---|---|
| **Transport** (network flake) | Retry with backoff, bounded (max 5). |
| **Format** (model emitted malformed output) | Bounded format-repair re-prompt loop, counted in evidence. |
| **Semantic** (critique won't converge, review HOLD exhausted, tests keep failing) | Route to the stage's `route_on_hold`, or **escalate**. |
| **Policy denial / budget breach** | Never retried. Fail closed, escalate. |

An escalation **parks the run**. `mambo escalation list` shows everything
waiting on a human; a disposition is recorded on the evidence chain before
anything moves again. Run `mambo escalation resolve --help` for the complete
governed syntax. Even `mambo kill <request-id>` becomes evidence.

---

## 14. Operating and maintaining the factory

If you end up running or maintaining MAMBO, these are the subsystems
you'll touch. ([ADR-0010](./architecture/adr/ADR-0010-deployment-topology.md)
is the deployment design of record.)

### Deployment topology

The factory is **local-first**: a single-tenant docker-compose stack on
one host, plus one host process — the run engine
([ADR-0010](./architecture/adr/ADR-0010-deployment-topology.md), as
simplified by [ADR-0014](./architecture/adr/ADR-0014-pipeline-simplification.md)).

> For the full runtime anatomy — every container and host process, the
> per-stage sandbox topology, and a stage-by-stage "what runs where"
> table — see the companion [container map](./container-map.md).

```mermaid
flowchart TD
    subgraph Host ["Operator host"]
        subgraph Compose ["docker-compose stack"]
            PG[(Postgres 16.6<br/>evidence · attribution · run state)]
            IN[intake service]
            VC[verify-chain timer]
            AL[alerter]
            BK[backup service]
            DB2[dashboard<br/>read-only program board]
        end
        EP[mambo-engine<br/><i>host process, launchd-supervised —<br/>resume loop + workflow driver;<br/>needs the host Docker daemon</i>]
        EP --> PG
        IN --> PG
    end
    EP --> PA[Plane A:<br/>ephemeral Linux containers]
    EP --> PB[Plane B:<br/>registered macOS worker]
```

- There is exactly **one workflow endpoint**: the `mambo-engine` host
  process (supervised as the `com.mambo.engine` launchd job, or via
  `scripts/engine-host.sh`). It runs on the host — not in a container —
  because it must drive the host Docker daemon to create Plane A
  sandboxes. One endpoint means one registration story and one restart
  verb; the old dual-endpoint "stale deployment" incident class is
  structurally impossible.
- `./scripts/control-plane-up.sh` rebuilds the engine and CLI binaries at
  `HEAD`, recreates the compose services, restarts the host engine, waits
  for its "resume loop up" line, and smoke-checks with `mambo doctor`.
- `mambo doctor` is a read-only report of every host prerequisite the
  golden path needs (binaries, scanners, env, connectivity); hung checks
  are time-bounded and reported as failures.
- The alerter's stuck-run detection is a check over the run-state table —
  the same table the dashboard and `mambo runs` read.

### Database migrations

`mambo migrate` is the **only** migration path for real databases
([ADR-0009](./architecture/adr/ADR-0009-schema-migrations.md)):

- Each crate that owns tables ships embedded SQL migrations
  (`crates/*/migrations/`), registered in one ordered registry by crate,
  name, and **content SHA-256**. A workspace test fails if a migration
  file exists but isn't registered.
- Applied migrations are **immutable**: if a registered file's hash no
  longer matches what was applied, the runner aborts. You never edit an
  applied migration — you add a new one.
- Runs are serialized by a Postgres advisory lock; each migration and its
  history row commit atomically together.
- **Role split:** migrations run as `factory_migrate` (DDL rights);
  runtime services connect as the narrower `factory_writer`, which — by
  grant — cannot UPDATE or DELETE evidence rows. The immutability of the
  audit log is a database permission, not a code convention.
- Tests never touch the real `factory` database. DB-backed test suites
  use a disposable-database harness (unique scratch DB per test, dropped
  with a zero-residue assertion) — see [crates/README.md](../crates/README.md).

### Backup and restore

The backup service (`crates/backup`) doesn't just take dumps — it
**proves them restorable**: each periodic `pg_dump` is restored into a
guarded scratch database, the evidence chain is verified inside it, and
only then does the dump get a `verified` manifest record (only verified
dumps count toward retention). Restore follows the
[backup-restore runbook](./operations/backup-restore.md): bring up Postgres, restore a
manifest-verified dump, run `verify-chain`, and only then start the other
services. A broken chain means stop and reach for an earlier verified
dump — never "restore and hope."

### Operator surfaces

| Surface | What it gives you |
|---|---|
| `mambo runs` / `crates/runs` | Typed queries over run state: queue position, sub-status, activity, spend. |
| `crates/dashboard` | Read-only web view; the landing page is the **ticket-centric program board**, plus run lists, timelines, and spend roll-ups. |
| `crates/alerter` | Periodic checks — chain health, stuck runs (via the run-state table), queue/spend thresholds, backup freshness — with deduplication and recovery notices to one configured channel. |
| `crates/consistency` | The three-way join: evidence stages ↔ telemetry spans ↔ attribution rows. Missing, duplicate, orphan, or mismatched records produce an *inconsistent* report. |
| `crates/mcp-operator` | A stdio [MCP](https://modelcontextprotocol.io) server exposing bounded, **read-only** run/escalation/evidence/artifact/cost queries — so an operator's own AI assistant can inspect the factory without any write authority. |

Write-capable operator actions are governed by
`config/operator-verbs.v1.toml`, which defines per-verb minimum principal
tiers, confirmation requirements, and ceilings on what agents may do —
the operator's own tools obey the same policy-as-data discipline as the
pipeline.

---

## 15. Walkthrough: one ticket, end to end

```bash
mambo ticket lint docs/tickets/phase-4/MY-TICKET.md   # free, deterministic spec check
mambo submit docs/tickets/phase-4/MY-TICKET.md        # intake → planning loop runs
mambo approve plan                                    # human ratifies the converged plan
mambo execute <planning-request-id>                   # members: code → verify → review → fix → test
mambo publish <execution-request-id>                  # scans + guards → review branch / draft PR
```

For an **epic**, the front door is `mambo program`: after Gate P and
Gate D ratification, the dispatch driver runs each ticket through the
same stages autonomously — including publish and bars-gated merge when
the delivery layer is configured — and you supervise through the gates,
the program board, and escalations instead of per-ticket verbs.

And at any point, full transparency:

```bash
mambo runs                    # every run: status, activity, spend
mambo runs show <request-id>  # one run's full timeline: stages, verdicts, dollars
mambo runs spend              # cost roll-ups per ticket
mambo escalation list         # everything waiting on a human
mambo verify-chain            # prove the audit log hasn't been tampered with
```

---

## 16. The one-paragraph summary

A ticket is linted for free, admitted with a risk tier and budget, and
planned by a generate → critique → revise loop whose evaluators are
*different models* bounded by *hard loop limits*. A human ratifies the plan
against its exact content hash. Sandboxed, internet-restricted agents then
implement it one member at a time, with deterministic verification and
independent model review between every attempt. The result is scanned,
guarded, and published with a tamper-evident evidence envelope, and a
policy-driven merge bar — not a hardcoded rule — decides how much human
approval it needs. Underneath, the system's own invariants are enforced
three times over: as schema validation, as runtime validators, and as
formally model-checked state machines whose properties run in `cargo
test`. At every gate, doubt fails closed and escalates to a human, and
every verdict, approval, and dollar lands on a hash chain you can verify
with one command.
