# ADR-0008: Token efficiency — minimum viable context as a built-in discipline

**Status:** Accepted · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
**Corpus traceability:** §3.6 input-token optimization evidence ("optimize selection, not blind truncation"; "filter tools per workflow/step"; "staged retrieval"; "measure input tokens by stage and source"), §3.12 economics; anti-pattern "dumping all tools and all context into every prompt".
**Source:** techniques validated with runnable benchmarks in the operator's *Minimum Viable Context* repository (prefix caching, reranking, local compression, distillation, AST repo maps, tool-schema routing), adopted selectively below. **All percentage figures in this ADR are measurements from that repo's reproducible benchmark scripts on its sample workloads — they are adopted as directional expectations, not guarantees, and will be re-measured on factory workloads with the per-stage token metrics this ADR mandates.**

## Context

Token cost is the factory's dominant marginal cost, and oversized context
degrades model accuracy as well as economics. The guiding question is
**"what is the smallest context that still produces the right answer?"** —
treating the context window as L1 cache, not a dumping ground. Optimization
must be built into the contracts and gateway now; retrofitting it means
re-plumbing every stage. Equally: cutting tokens that breaks output is not
optimization, so every technique needs a quality check and a measured baseline.

## Decision

Four techniques are adopted now as architectural invariants; two are
explicitly deferred with reserved slots.

### Adopted in v1

1. **Prefix-stable prompt assembly (gateway invariant).** The gateway assembles
   every direct model call from segments ordered by volatility: (a) static
   skill/persona and instructions, (b) semi-static schemas and tool
   definitions, (c) per-request context artifacts, (d) dynamic metadata
   (request id, timestamps) — **dynamic content never precedes static content**
   (the "dynamic header bug": one mutated token at position 0 invalidates
   100% of a warm provider KV cache). Provider-reported `cached_tokens` are
   recorded per invocation; **cache-hit rate is a standing metric** with an
   alert on regression, so a prompt-assembly mistake is caught by telemetry,
   not code review. *Distinction from ADR-0006's "no caching": that rejected
   building our own response cache (poisoning/ACL risk); provider-side prefix
   caching is stateless-to-us, discounted, and risk-free.*

2. **Static per-stage tool allowlists (contract field).** Each stage contract
   names the tools/MCP servers the adapter may mount (`tool_allowlist`); the
   global catalog is never injected. At factory scale, per-stage tool needs are
   known at design time, so a deterministic allowlist achieves the full
   benchmark benefit (85–100% schema-token reduction and better tool-selection
   accuracy, per the source repo's benchmarks) with zero inference cost. A learned router becomes relevant only
   if tool catalogs become dynamic (gap ledger).

3. **Structural repo maps over file dumps (`context-snapshot` stage).** The
   deterministic context-snapshot stage produces a tree-sitter-derived symbol
   map artifact (files, symbols, signatures, line ranges) for each target repo.
   Direct gateway stages (critique, happy gate, review support) receive the
   **map plus targeted line-range fetches**, never whole files by default
   (~93% input reduction on the source repo's direct-call benchmark). CLI coding
   agents receive the map as an orientation artifact to reduce exploratory
   file reads. Known failure mode (module-level items missed by naive
   function-only indexing) is covered by indexing top-level items explicitly.

4. **Minimum-context stage inputs with per-stage measurement.** Stages receive
   only the named, content-addressed inputs in their contract — no ambient
   conversation state, no "forward everything" (already enforced by the stage
   contract; restated here as the governing principle). The attribution store
   records input tokens **by stage and by input artifact**, so optimization
   targets measured context cost, not intuition. Aggressive prompt minification
   without a quality baseline is treated as a defect, not a win.

### Deferred with reserved slots

5. **Cross-encoder reranking:** requires the retrieval/context service v1
   deliberately lacks (gap ledger #6). The context-snapshot artifact interface
   is the slot it plugs into.
6. **Prompt distillation flywheel:** the risk-tier policy's 10% sampling floor
   accumulates exactly the labeled data a teacher→student loop needs. First
   candidate when volume justifies it: the intake tier classifier. Local
   LLMLingua-style compression is likewise deferred (adds an ML runtime;
   corrupts structured content at aggressive rates per the source benchmarks).

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Adopt all six techniques now | Rejected | Reranking/compression/distillation need services, data, or runtimes v1 lacks; premature adoption adds dependencies without measured need. |
| Defer all optimization to Phase 3 | Rejected | Prompt ordering, tool allowlists, and stage-input discipline are contract-level properties; retrofitting re-plumbs every stage. |
| Learned tool router (local decision model) | Rejected for v1 | Static allowlists dominate at known, small per-stage tool sets; revisit if catalogs become dynamic. |

## Consequences

- Positive: token discipline is enforced by contracts and the gateway rather
  than author vigilance; cache-hit rate and per-stage input tokens become
  demo-grade metrics; the deferred slots give the roadmap a credible
  optimization arc.
- Negative: tree-sitter indexing is new deterministic code to build and test
  (bounded: symbols + line ranges, not full static analysis); prefix-stable
  assembly constrains prompt templating freedom.
- Schema impact: `stage-contract.v0` gains `tool_allowlist`;
  `evidence-envelope.v0` model invocations gain `cached_input_tokens`;
  attribution rows gain per-input-artifact token counts.
