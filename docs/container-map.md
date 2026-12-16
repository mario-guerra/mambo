# MAMBO container map — where the pipeline actually runs

This is a companion to the [pipeline overview](./pipeline-overview.md).
That document explains *what each stage does*; this one explains *which
process or container does it* — the runtime anatomy of MAMBO. Read it
when you need to know what's actually running on the box, which service
to restart, or where a stage's logs live.

Source of truth for everything here:
[infra/compose/docker-compose.yml](../infra/compose/docker-compose.yml),
[infra/plane-a/](../infra/plane-a/README.md),
[config/plane-a.toml](../config/plane-a.toml), and
[ADR-0014](./architecture/adr/ADR-0014-pipeline-simplification.md).

**Contents**

1. [The three kinds of runtime](#1-the-three-kinds-of-runtime)
2. [The whole machine on one diagram](#2-the-whole-machine-on-one-diagram)
3. [The compose stack: six long-running containers](#3-the-compose-stack-six-long-running-containers)
4. [Host processes: the engine, the CLI, and Plane B](#4-host-processes-the-engine-the-cli-and-plane-b)
5. [Plane A: the ephemeral sandbox containers](#5-plane-a-the-ephemeral-sandbox-containers)
6. [How a sandboxed agent calls a model](#6-how-a-sandboxed-agent-calls-a-model)
7. [Stage-by-stage: what runs where](#7-stage-by-stage-what-runs-where)
8. [Why the boundaries are drawn this way](#8-why-the-boundaries-are-drawn-this-way)

---

## 1. The three kinds of runtime

Everything in MAMBO runs as one of three kinds of process:

| Kind | Lifetime | Examples |
|---|---|---|
| **Compose containers** | Long-running, started by `docker compose` | Postgres, intake, alerter, backup, dashboard, verify-chain |
| **Host processes** | Long-running (`mambo-engine`) or on-demand (`mambo` CLI) | The workflow engine, operator commands, publish scanners |
| **Ephemeral stage containers** | Created for *one stage*, destroyed after | Plane A sandbox + its personal egress proxy |

The split is deliberate:

- Things that need the **Docker daemon** (creating sandboxes) or **host
  tools** (git, scanners, Xcode) run on the host.
- Things that are **services with state or a port** run in compose.
- Things that run **untrusted agent code** get a fresh, throwaway
  container with no direct internet — every time.

---

## 2. The whole machine on one diagram

```mermaid
flowchart TB
    OP["Operator<br/><i>mambo CLI · browser</i>"]

    subgraph HOST ["Operator host (macOS)"]
        ENG["mambo-engine<br/><i>host process, launchd job<br/>com.mambo.engine</i><br/>resume loop · all workflow logic ·<br/>in-process model gateway + facade"]
        PB["Plane B worker<br/><i>host process, separate UID</i><br/>macOS / Xcode stages only"]

        subgraph COMPOSE ["docker compose: mambo-control-plane"]
            PG[("postgres<br/>factory DB: evidence chain,<br/>attribution, run state")]
            IN["intake<br/>:3000 admission API"]
            VC["verify-chain<br/>daily chain audit"]
            AL["alerter"]
            BK["backup"]
            DB["dashboard<br/>:8088 read-only"]
        end

        subgraph PLANEA ["Plane A (per stage, ephemeral)"]
            SC["stage container<br/><i>agent + workspace</i>"]
            PX["stage proxy<br/><i>squid, allowlist</i>"]
            SC --- PX
        end
    end

    LLM["Model providers<br/>(OpenAI, Anthropic, ...)"]
    GH["GitHub<br/>(App identity)"]

    OP -->|submit ticket| IN
    OP -->|read| DB
    IN -->|admit + enqueue<br/>one transaction| PG
    ENG <-->|run state · evidence| PG
    IN -.-> PG
    VC --> PG
    AL --> PG
    BK --> PG
    DB --> PG
    ENG -->|creates & destroys| PLANEA
    ENG --> PB
    PX -->|allowlisted domains only| LLM
    SC -->|model calls via facade| ENG
    ENG -->|planning-stage calls| LLM
    ENG -->|publish / PR| GH
```

Key fact to internalize: **there is exactly one brain** — `mambo-engine`
on the host. The compose containers are its database and its chores
(auditing, alerting, backing up, displaying). The Plane A containers are
its disposable hands.

---

## 3. The compose stack: six long-running containers

All compose services sit on one private bridge network
(`control-plane`); the only host-published ports are **loopback-only**.

| Service | What it runs | Port (loopback) | DB credential | Job |
|---|---|---|---|---|
| **postgres** | Postgres 16.6 | — (15432 via optional `postgres-dev` proxy, dev profile only) | superuser lives here | The `factory` database: evidence chain, attribution ledger, run-state table, approvals, publication records. Its named volume holds the Phase 1 evidence chain and is never recreated. |
| **intake** | `crates/intake` HTTP service | `127.0.0.1:3000` | `factory_writer` | The admission front door. `mambo submit` POSTs the request envelope here (with the operator token); intake validates, classifies risk, records admission **and enqueues the run row in the same transaction** — that single durable write is what makes workflow starts exactly-once. Mounts the repo read-only. |
| **verify-chain** | `mambo verify-chain --json` in a daily loop | — | `factory_writer` | The standing auditor: recomputes the evidence hash chain every 24 h and **exits nonzero on failure**, so a broken chain is a visibly dead container, not a quiet log line. |
| **alerter** | `crates/alerter` | — | `factory_writer` (read paths) | Periodic checks: chain health, **stuck runs** (run-state rows in flight too long), queue depth, daily-spend fraction, backup staleness (reads the backup manifest read-only). One notification channel: local JSONL by default, webhook via `.env`. |
| **backup** | `crates/backup` | — | **superuser — confined to this service only** | Scheduled `pg_dump`, restored into a scratch database and chain-verified *before* the dump is published to a host bind mount (outside the VM failure domain). Only verified dumps count. |
| **dashboard** | `crates/dashboard` | `127.0.0.1:8088` | `factory_writer`, but every connection forces `default_transaction_read_only=on` | Server-rendered read-only UI: the ticket-centric program board (landing page), run timelines, spend roll-ups. |

Two things worth noticing as patterns:

- **Credentials narrow with the job.** Only `backup` holds the superuser
  URL (it must create scratch databases); everything else uses the
  writer role, and the dashboard additionally forces read-only at the
  connection level. A compromised dashboard *cannot* write, by grant.
- **Health checks prove boot, not reachability.** Each service writes a
  readiness marker or answers a probe that is DB-independent, so "the
  container is up" and "the database is reachable" stay separate facts.

> **What's deliberately gone** (ADR-0014): the Restate workflow-engine
> container and its volume, the second "planning endpoint" container,
> and the Jaeger + OTel-collector pair. The compose file's comments mark
> each grave and why.

---

## 4. Host processes: the engine, the CLI, and Plane B

### `mambo-engine` — the one workflow endpoint

A single Rust binary (built from `crates/orchestration`), supervised as
the launchd job `com.mambo.engine`
([infra/host/com.mambo.engine.plist](../infra/host/com.mambo.engine.plist)),
restarted by `scripts/control-plane-up.sh`. It is a host process — not a
container — for one hard reason: **it must drive the host Docker daemon**
to create and destroy Plane A sandboxes, and a containerized endpoint
can't (that limitation caused the old dual-endpoint incident class).

Everything stateful about a run lives in Postgres; the engine itself is
restartable at any moment. Inside this one process live:

- the **resume loop** (scans run-state, re-enters in-flight runs);
- all **workflow logic** — planning, decomposition, dispatch, execution,
  delivery;
- the **model gateway** (routing, budgets, attribution) — a library, not
  a service: planning stages call providers directly from here;
- the per-stage **gateway facade** (see §6) — the only door through
  which sandboxed agents reach a model.

### `mambo` — the operator CLI

On-demand host process for every operator verb: `submit` (HTTP to
intake), `approve`, `execute`, `publish`, `merge`, `runs`, `escalation`,
`verify-chain`, `doctor`, `migrate`. Publish admission scanners
(`gitleaks`, `cargo-deny`) are host binaries invoked by whichever
process publishes — CLI or engine.

### Plane B — the macOS worker

For stages that genuinely need macOS (Xcode/iOS): a registered host
worker process running under a separate OS user (`fab-factory`), which
spawns the agent under a second user (`fab-worker`), with a janitor
that kills processes and resets the home/workspace between stages, and
per-user firewall rules denying the agent user everything local except
the scoped gateway port
([ADR-0005](./architecture/adr/ADR-0005-execution-planes.md)). No
container — the isolation is UID + firewall + janitor instead.

---

## 5. Plane A: the ephemeral sandbox containers

When the engine runs an execution stage (code, fix, review, verify,
test), `crates/sandbox` builds this topology **from scratch, per
stage**, and destroys all of it afterward:

```mermaid
flowchart LR
    WS["workspace<br/>bind mount"] --- SC

    subgraph INET ["per-stage internal network<br/><i>internal: true — no route out</i>"]
        SC["stage container<br/><i>digest-pinned image:<br/>Rust toolchain + pinned agent<br/>CLIs, non-root user</i>"]
        PX["stage proxy<br/><i>squid, digest-pinned,<br/>policy rendered per stage</i>"]
    end

    SC -->|only route| PX
    PX --> EG["mambo-plane-a-egress<br/>network"]
    EG -->|allowlisted<br/>domains only| NET["crates.io · npmjs ·<br/>model facade · ..."]
```

The rules, each load-bearing:

- **The image is pinned by digest** in `config/plane-a.toml`, built only
  by `infra/plane-a/build.sh` (which pushes through a loopback-only
  local registry to get a digest, then verifies agreement with the
  config). Never a floating tag — "latest" is not evidence.
- **The stage container joins exactly one network**, its own
  `internal: true` net, which Docker gives no route to anything. Its
  *only* path anywhere is the proxy.
- **The proxy is dual-homed** (internal net + shared egress net) and
  enforces a **per-stage-name domain allowlist** — e.g. `verify` and
  `test` may reach `crates.io`/`registry.npmjs.org` and nothing else.
  The squid policy is rendered fresh per stage, stamped with
  `{request_id, stage_id, stage_name}`, and validated with
  `squid -k parse` before the proxy starts. Every denial is a structured
  log line carrying those IDs.
- **Nothing persists**: no named volumes, no privileged mode, no Docker
  socket mounts. `destroy` removes container, proxy, network, rendered
  policy, and workspace. Artifacts survive only because the stage runner
  extracts them into the CAS first.
- `infra/plane-a/smoke.sh` and the `plane_a_live` cargo test are the
  operator-runnable proofs that these isolation claims hold on the real
  daemon.

---

## 6. How a sandboxed agent calls a model

The agent inside a stage container has no API keys and no internet — yet
the code/fix/review stages need an LLM. The path
(`crates/model-gateway/src/facade.rs`):

```mermaid
sequenceDiagram
    participant R as stage runner (engine)
    participant F as gateway facade<br/>(loopback listener in engine)
    participant A as agent in stage container
    participant P as stage proxy
    participant M as model provider

    R->>F: register stage {request, stage, name}<br/>→ one bearer token, ephemeral port
    R->>A: launch agent with facade URL + token
    A->>P: POST /v1/responses (to host.docker.internal:port)
    P->>F: forwarded — that exact host:port is allowlisted
    F->>F: check token · identity headers ·<br/>wire profile · budget
    F->>M: provider call via the one GatewaySession
    M-->>A: response (attributed + costed on the way back)
    R->>F: stage ends → revoke token (further calls: 401)
```

Why it's shaped this way:

- The facade binds **loopback on the host**, on a **per-stage ephemeral
  port**; the stage's proxy policy allowlists exactly that `host:port`.
  So the agent can reach *its* gateway lease and nothing else of the
  host.
- One **bearer token per stage registration**, revoked at stage end.
  All calls serialize through a single admitted `GatewaySession`, so
  cumulative spend and turn accounting can't be split or bypassed — the
  facade is *structurally incapable* of making an unattributed model
  call.
- Fail-closed ladder before any provider is touched: bad token → 401,
  wrong identity headers → 403, malformed wire profile → 400, budget
  refusal → 429, provider failure → 502.

Planning stages don't need any of this: they are direct library calls to
the gateway *inside* the engine process (no sandbox, no facade), because
no untrusted agent subprocess is involved.

---

## 7. Stage-by-stage: what runs where

The complete mapping from [pipeline stage](./pipeline-overview.md) to
runtime:

| Pipeline step | Runs in | Notes |
|---|---|---|
| Ticket lint (`mambo ticket lint`) | `mambo` CLI (host) | Offline, deterministic — no services needed. |
| Submit / admission | CLI → **intake container** | HTTP POST to `:3000`; admit + enqueue in one Postgres transaction. |
| intake-classify, context-snapshot | **engine** | Deterministic code in the engine process. |
| product, architect, critique, revise, happy-gate, tickets (planning) | **engine** → providers | Probabilistic *direct gateway calls* from the engine; no sandbox (empty tool allowlist by contract). |
| member lint, PRD lint, Gate-D validation | **engine** | Deterministic. |
| design verify | **engine** → host TLC | Engine invokes the pinned `scripts/design-verify.sh` checker on the host. |
| Plan approval (`mambo approve plan`) | CLI (host) | Digest-bound approval row in Postgres; engine consumes it. |
| code, fix (builder agent) | **Plane A stage container** | Pinned agent CLI per `config/harness.v1.toml`; model calls via the facade. |
| review (reviewer agent) | **Plane A stage container** | Different model *and* different harness than the builder. |
| verify, test (deterministic) | **Plane A stage container** | No model traffic; proxy allowlist = dependency registries only. |
| macOS/Xcode stages | **Plane B worker** (host) | UID split + janitor instead of a container. |
| Publish (scans, branch/PR) | CLI or **engine** (delivery layer) | Scanners are host binaries; same records either way. |
| Merge (bars evaluation) | CLI or **engine** (delivery layer) | Reads evidence; writes merge records. |
| Chain audit | **verify-chain container** (daily) + CLI on demand | |
| Monitoring / alerts / backups / UI | **alerter / backup / dashboard containers** | Continuous chores over Postgres. |

---

## 8. Why the boundaries are drawn this way

If you remember nothing else, remember the reasoning — it tells you
where new things belong:

1. **Trust decides the runtime.** Untrusted agent code → throwaway
   container behind an allowlisting proxy. Trusted deterministic code →
   the engine. Human-invoked actions → the CLI. If you're adding a step
   that runs model-generated code, it belongs in a sandbox, full stop.
2. **One brain, restartable.** All sequencing lives in one host process
   whose entire state is in Postgres. Debugging any orchestration
   question is `psql`; recovering from any crash is "the resume loop
   re-enters."
3. **Blast radius shapes credentials.** Superuser exists in exactly one
   container (backup); the writer role cannot mutate evidence; the
   dashboard cannot write at all; sandboxes hold no secrets whatsoever —
   only a revocable, single-stage facade token.
4. **Everything external is pinned.** Postgres, squid, the sandbox
   image, the agent CLIs, the scanners, the TLC jar: version- or
   digest-pinned, verified before use. A runtime you can't name exactly
   is a runtime you can't produce evidence about.
5. **Loopback by default.** Every host-published port (intake `:3000`,
   dashboard `:8088`, dev Postgres `:15432`, facade leases) binds
   `127.0.0.1`. Nothing about the control plane is reachable off-box.
