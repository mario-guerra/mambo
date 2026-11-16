# ADR-0007: Observability — evidence for audit, OpenTelemetry for diagnostics, attribution for economics

**Status:** Accepted · **Date:** 2026-11-16 (Phase 0 freeze; drafted 2026-11-15, revised through two independent critique rounds — see [README.md](README.md)) · **Owner:** Mario Guerra
**Corpus traceability:** §3.11 observability, §3.12 economics, SF-Q-016/017/018, SF-DEC-008 (evidence travels with the change); anti-patterns "traces retaining secrets or sensitive context indefinitely" and "measuring tokens as value".

## Context

The operator must be able to audit every step of every workflow and account for
every dollar of model spend. Audit, diagnostics, and economics have different
consumers, retention needs, and sensitivity profiles; serving all three from
one logging pipeline produces an audit trail with retention holes and traces
full of sensitive payloads.

## Decision

Three deliberately separated data products sharing one correlation key
(`request_id` + `stage_id`):

### 1. Audit — the evidence store is the system of record

- The evidence envelope (Postgres + content-addressed artifacts) is the
  **only** authoritative audit surface. Every stage execution, verdict,
  attempt, policy decision, approval, and model invocation is recorded there
  per `contracts/schemas/evidence-envelope.v0.schema.json`.
- **Tamper-evident, not "immutable"** — and by named mechanisms, not adjectives:
  1. The writer role's Postgres grants are `INSERT` and `SELECT` only — no
     `UPDATE`, no `DELETE`, no DDL. Only a separate migration role (never used
     by the running system) can alter the schema. The writer role's
     credentials **exist only inside the control-plane compose network** —
     never on an execution plane — so a compromised agent cannot acquire them
     and forge records with valid chains (ADR-0005 lateral-movement controls).
  2. Each evidence record carries a store-assigned, strictly monotonic global
     `seq` (Postgres sequence) and `prev_record_hash` — a **single
     factory-wide SHA-256 hash chain ordered by `seq`**, not a per-request
     chain. Mutating any record breaks the chain; **deleting a record or an
     entire request leaves a `seq` gap and a broken link** — whole-request
     deletion (the acceptance-rate laundering primitive) is as visible as
     single-row tampering.
  3. Optional external anchoring (periodic chain-head hash committed to a git
     ref or posted to an external timestamping service) is the documented
     upgrade path for adversarial settings; at n=1 the threat model is
     accidental mutation and honest-mistake coverup, which 1+2 defeat.

  **Verification tooling (Phase 1 deliverables, tracked in the ref-arch
  milestones, not yet built):** a `verify-chain` command that recomputes the
  global chain and reports gaps/breaks; a conformance test asserting the
  running service cannot `UPDATE`/`DELETE` an evidence row; and the
  evidence↔span↔attribution-row consistency test named under Consequences.
  The schema invariant suite (`contracts/tests/`) exists today and runs in CI.
- Audit queries never depend on logs or traces. Acceptance test: any PR → full
  evidence envelope in one query (reference architecture N5).
- Prompt/output payloads are stored as content-addressed artifacts with an
  explicit retention class — never inline in traces or logs.

### 2. Diagnostics — OpenTelemetry-native tracing

- Rust `tracing` instrumentation from the first line of Phase 1 code:
  one span per workflow run, stage, agent subprocess, GitHub mutation, and
  model call; exported via OTLP.
- Model-call spans follow the **OTel GenAI semantic conventions**
  (`gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.usage.input_tokens`,
  `gen_ai.usage.output_tokens`), plus factory attributes
  (`factory.request_id`, `factory.stage_id`, `factory.risk_tier`,
  `factory.skill_hash`).
- **Payload rule:** spans carry references (artifact ids, content hashes,
  byte/token counts) — never prompt text, diffs, or secrets. Trace retention is
  short (14 days default); nothing audit-relevant may exist only in a trace.

### 3. Economics — metrics derived from attribution rows

- The model gateway (ADR-0006) writes one attribution row per invocation; the
  stage runner writes one row per stage. Metrics are computed from these rows,
  not parsed from logs.
- First-class metrics: cost per request / per stage / **per accepted outcome**;
  budget utilization distribution; cache-hit rate (provider-reported cached
  tokens ÷ input tokens); **wasted-cost ratio** (spend attributable to `hold`/
  `fail`/abandoned paths); input tokens per stage per source; gateway p95
  overhead; stuck-workflow count; human-touch rate per tier.

### Backend

Grafana **Tempo** (traces) + **Prometheus** (metrics) + **Grafana**
(dashboards) added to the control-plane docker-compose stack. Logs go to
stdout/container logs in structured JSON (promotable to Loki later; deferred —
evidence + traces cover the audit and diagnostic needs).

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| SaaS observability (Datadog/Honeycomb/Langfuse) | Rejected for v1 | External data flow from a privacy-sensitive system; recurring cost; weaker "runs on a laptop" demo. OTLP export means any of them is a config change later. |
| Logs-as-audit (grep the logs) | Rejected | Retention and structure guarantees are wrong for audit; corpus requires evidence as a first-class artifact. |
| LLM-specific observability framework only | Rejected | GenAI semconv over vanilla OTel gives the same data without a parallel pipeline; workflow/stage spans matter as much as model spans. |

## Consequences

- Positive: audit answers come from a schema'd store; Grafana dashboards
  (cost per accepted outcome, cache-hit rate, wasted spend) are standing demo
  collateral; one correlation key spans all three products.
- Negative: three sinks to keep consistent — mitigated by emitting evidence,
  span, and attribution row from the same code path in the stage runner;
  a conformance test (Phase 1, with the stage runner) asserting every evidence stage record has a matching span id
  and attribution rows.
- Compose stack grows by two containers (Tempo, Prometheus) + Grafana.
