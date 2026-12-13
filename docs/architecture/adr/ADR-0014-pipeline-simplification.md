# ADR-0014: Pipeline simplification — host-only endpoint, Postgres state machine, diagnostics trim

**Status:** Accepted · **Date:** 2026-12-13 (operator-directed T3; ratified
by Mario Guerra after the program-20 v2 run and the hill-climbing buildout)
· **Owner:** Mario Guerra
**Supersedes:** ADR-0001 (durable orchestration via Restate) — replaced per
§S2 below. **Amends:** ADR-0007 / reference-architecture §9 — diagnostics
trace plane deferred per §S3 (reference-architecture amendment A3).

## Context

Two production program runs (program-331 v1, program-20 v2) plus the
hill-climbing buildout produced an evidence-backed verdict: the factory's
output quality comes from process discipline — the evidence chain, stage
contracts, critique/gate loops, frozen schemas, spend ceilings — not from
the orchestration and observability plumbing. The plumbing produced the
worst incidents while delivering guarantees the workload does not exercise:

- **Dual planning/execution endpoint.** The compose `planning-endpoint`
  container cannot reach the Docker daemon, so
  `scripts/execution-endpoint-host.sh` re-registers a host binary as the
  latest deployment — and must be re-run after every compose restart or new
  invocations route to a container that cannot execute. The stale-build and
  kill-misparse incidents traced through this split.
- **Restate** buys durable journaled workflows, deterministic re-dispatch,
  and invocation dedup — for a sequential, human-paced, single-machine
  pipeline. Its live costs: the h2-keepalive retry loop that wedged a run
  ~2 h and re-bought the same model call per retry (the 15m
  `HTTP2_KEEP_ALIVE_TIMEOUT` override is pinned in `docker-compose.yml` as
  the scar); the dual-endpoint hack; per-service timeout-patch ceremony
  (75m × 10 services); invocation purging after bad deployments; completed
  invocations retention-purged within ~24 h, leaving the operator unable to
  tell "finished" from "vanished"; and an opaque debugging surface — every
  incident was diagnosed with psql + the Restate CLI, never its journal.
  The v2 run's final stall (dispatch invocation gone from `sys_invocation`
  with no record of why) was the deciding incident.
- **jaeger + otel-collector** ran for weeks and were consulted in zero
  incidents. Every investigation went through the evidence chain, Postgres,
  and endpoint logs.

The factory already maintains its own durable record: the evidence chain is
an event-sourced system of record, and `facts.rs` reconstructs full dispatch
state from it today. Restate's journal is a second source of durable truth
the design makes redundant. With B1 (idempotent side effects, landed
2026-12-13) a crash costs one re-run of one stage — bounded re-spend, not an
architecture.

Multi-program concurrency is not wanted soon (operator answer to the
commit-vs-replace fork, 2026-12-13); ADR-0001's port boundary already
confines orchestrator substitution to `orchestration` adapters.

## Decision

Three operator-ratified moves, sequenced:

### S1 — Collapse to one host-only endpoint (ratified; execute first)

Delete the `planning-endpoint` compose service and its Dockerfile. The host
process is the sole workflow endpoint, supervised by a host-level unit
(launchd) rather than compose. Intake's admission path is unchanged until
S2 cuts over.

### S2 — Replace Restate with a Postgres state machine + resume loop (ratified)

Remove the Restate server, SDK, and ingress from the architecture:

1. **Durable run state** lives in Postgres alongside the evidence chain
   (which remains the system of record; the run-state table is a projection
   that makes "in flight" queryable without replaying the chain).
2. **A single resume loop** scans for in-flight requests at startup and on
   a poll interval, re-entering the next stage. B1 idempotency keys make
   re-entry safe; completion reuse makes it cheap.
3. **Intake enqueues directly** (atomic with admission, which already
   writes durable records via `FACTORY_WRITER_DATABASE_URL`) — no ingress
   hop.
4. **Workflow services become plain functions** driven by the loop; stage
   logic is already engine-idiom-free by ADR-0001 convention.
5. **The alerter's** failed-invocation introspection is replaced by a
   stuck-run check over the run-state table.
6. **Decommission** the restate compose service and volume (archived
   first). Cutover requires the reference-architecture F6/N1
   fault-injection acceptance tests to pass under the new engine, and an
   operator checkpoint before the Restate service is removed.

N1's <60 s recovery claim is re-validated, not assumed. Worst case per
crash is one stage's re-spend, capped by B1.

### S3 — Cut the diagnostics trace plane (ratified; ref-arch §9 amended)

Remove `jaeger` and `otel-collector` from the compose stack; OTLP export
becomes optional config (`MAMBO_OTLP_ENDPOINT` unset = no-op). The
diagnostics plane is **deferred until a workload demonstrably needs it**,
recorded as reference-architecture amendment A3. The audit plane (evidence
store) and economics plane (gateway/stage attribution) are untouched and
remain the two live data products.

### Explicitly not simplified, under any outcome

Evidence store + hash chain + attribution, stage contracts, critique/gate
discipline, frozen schemas, spend reservations/ceilings. Any work under
this ADR that would touch these is out of scope by construction.

## Consequences

- One endpoint, one registration story, one restart verb; the
  stale-deployment class of incident is structurally impossible.
- Orchestration state is debuggable with the same tool as everything else
  (psql against the factory database) and visible to the dashboard without
  an introspection side channel.
- The keepalive/purge/timeout-patch ceremony and the restate container +
  volume disappear; the control plane shrinks from 11 services toward 8.
- Exactly-once workflow starts move from Restate ingress dedup to intake's
  existing durable admission write (same guarantee, one fewer hop).
- The ADR-0001 write-up and incident analysis are retained as enterprise
  collateral: durable-execution engines are the right tool for fan-out
  fleets and multi-node failover; this workload is neither, and the
  evidence chain was already the durable truth.
- Reinstating diagnostics later is config + compose (OTLP export stays
  compiled in); reinstating durable execution later re-enters through the
  same `orchestration` port boundary ADR-0001 established.
