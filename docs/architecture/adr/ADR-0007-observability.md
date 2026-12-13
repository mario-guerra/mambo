# ADR-0007: Observability — evidence for audit, OpenTelemetry for diagnostics, attribution for economics

**Status:** Accepted, amended 2026-12-13 (ADR-0014: the diagnostics trace plane is deferred until a workload demonstrably needs it; audit and economics planes unchanged) · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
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
  2. A **single factory-wide SHA-256 hash chain with a gapless, serialized
     counter.** Chain metadata (`seq`, `prev_record_hash`, `record_hash`) are
     `NOT NULL` **store columns** — deliberately not fields of the JSON
     envelope, so there is no "optional in pre-insert renderings" loophole:
     a record physically cannot exist in the store without them.

     **Counter assignment (gapless by construction, not by sequence):**
     a Postgres `SEQUENCE` is explicitly **not** used — `nextval` is
     non-transactional, so aborted inserts and crashes burn numbers and
     gaps become routine noise rather than evidence. Instead, a single
     `chain_head` row holds `(last_seq, last_hash)`. Every evidence insert
     is one transaction: `SELECT … FOR UPDATE` on the chain-head row,
     `seq := last_seq + 1`, compute `record_hash`, insert the record,
     update the head. An aborted transaction rolls back the head update
     too, so **a `seq` gap is impossible under normal operation** — if
     `verify-chain` ever finds one, that genuinely is evidence of deletion,
     with no false-alarm flood and no gap-blindness.

     **Concurrency:** the row lock serializes all evidence writes. Two
     stages finishing simultaneously cannot both chain to the same head —
     the second blocks until the first commits, then chains to the new
     head. This is a deliberate throughput trade: evidence writes are
     factory-wide serialized. At n=1 scale (a handful of records per
     stage, stages running minutes) this is single-digit writes per
     second at worst, far below what one row lock sustains; the scaling
     path if that ever changes (per-shard chains with periodic
     cross-links) is gap-ledger entry #20, not a silent assumption.

     **Hash definition (so `verify-chain` is implementable without a
     canonicalization dependency):** the envelope is stored as verbatim
     UTF-8 bytes (`bytea`) and **never re-serialized** for verification.
     `record_hash = SHA-256( ASCII-decimal(seq) ‖ 0x0A ‖
     lowercase-hex(prev_record_hash) ‖ 0x0A ‖ stored envelope bytes )`,
     with 64 ASCII zeros as the genesis `prev_record_hash`. Verification
     re-hashes the stored bytes exactly as written; JSON canonicalization
     (RFC 8785 or otherwise) is never needed because no party ever
     re-serializes the payload.

     **Grants refinement:** the writer role gets `INSERT`/`SELECT` on
     evidence tables plus `UPDATE` on the single-row `chain_head` table
     only (the head is a cursor, not evidence). Rolling the head backward
     to append a forged fork fails: real records cannot be deleted (no
     `DELETE` grant) and `seq` carries a `UNIQUE` constraint, so the
     forged record collides on insert.
  3. Optional external anchoring (periodic chain-head hash committed to a git
     ref or posted to an external timestamping service) is the documented
     upgrade path for adversarial settings; at n=1 the threat model is
     accidental mutation and honest-mistake coverup, which 1+2 defeat.

  **Verification cadence — a chain nobody reads is a decoration.** The
  chain is verified on schedule, not on suspicion: `verify-chain` runs
  (a) **before every ratchet evaluation** — autonomy never loosens on
  evidence whose chain has not been verified since the last promotion
  (precondition recorded in `docs/policies/risk-tiers.md`); (b) on a
  daily timer; (c) before any evidence export or publication. A failed
  verification freezes the ratchet at its current tier and pages the
  operator; a break discovered by the timer is bounded to at most one
  day old, not "whenever someone happens to run the tool".

  **Operational vocabulary, defined once for the whole package:** wherever
  this package says "security event: … page the operator", the control is
  the **fail-closed action** (ratchet frozen, plane refused registration,
  export blocked, request held) and the "page" is a local notification to
  the sole operator. v1 has no alerting infrastructure and claims none —
  gap ledger #22.

  **Verification tooling (not yet built; enumerated and sequenced in the
  ref-arch §10 verification bill, where each check gates the claim it
  protects rather than Phase 1 wholesale):** a `verify-chain` command that recomputes the
  global chain from the stored bytes per the hash definition above and
  reports any break or `seq` discontinuity; a conformance test asserting the
  running service cannot `UPDATE`/`DELETE` an evidence row; a
  **contract↔evidence consistency test** that joins each stage record to its
  originating stage contract on `stage_id` and asserts `kind` and
  `verdict_kind` match the contract (JSON Schema cannot check cross-document
  consistency — this named test is the enforcement, not the honor system);
  and the evidence↔span↔attribution-row consistency test named under
  Consequences. Three more, added after critique round 7: an
  **evaluator-independence test** that, for each request, asserts the
  `happy-gate` stage's `model_invocations` model set is **non-empty** and
  disjoint from the
  plan-authoring `architect` and `revise` stages' (the empty set is disjoint
  from everything; a vacuous pass must not loosen autonomy) — the independence ratchet precondition in
  `docs/policies/risk-tiers.md` consumes this check; a
  **credential-revocation check** that mints a GitHub installation token,
  revokes it, asserts the platform rejects it afterward, and asserts every
  mint audit row has a matching revocation row or a
  recorded policy exception — quantified over the mint rows, so the check
  enumerates its own domain from the store it audits (ADR-0004); and **renderer hostile-string
  fixtures** — forged check-passed blocks, `@`-mentions, HTML comments,
  oversized envelopes — asserting the rendering discipline below. The schema
  invariant suite (`contracts/tests/`) exists today
  and is run locally on every contracts change (CI wiring exists and
  activates when the repo gains a remote).

  **Rendering discipline — the PR-comment surface.** The envelope renders
  into a PR comment for implement requests, and that comment is where the
  human makes T2/T3 approval decisions — while the envelope is full of
  agent-influenced free text (failure summaries, `acceptance_basis`,
  exception `detail`, verdict defects). The renderer therefore treats every
  envelope string as hostile, the same stance artifact collection takes in
  ADR-0005: strings render as escaped literals or code spans, never as raw
  markdown; `@` is neutralized so agent text cannot mention arbitrary users;
  no HTML passes through (hidden-comment smuggling); URLs render as plain
  text, not links. Structure — headings, tables, status marks — comes only
  from the renderer's own template, so agent text cannot forge a
  `security-review: passed` block. GitHub caps comments at 65,536
  characters: truncation is deterministic and lowest-priority-first —
  per-stage detail drops before stage summaries, which drop before policy,
  approvals, and outcome, which never drop — and every comment ends with the
  request id and envelope content hash as a **reference, not a hyperlink**:
  the evidence store is compose-internal by design, no browser can reach it,
  and it will not be exposed to make a link resolve. The operator retrieves
  the full envelope with the factory CLI (`fab evidence <request_id>`).
  What falls off the comment is detail, never the verdict.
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
