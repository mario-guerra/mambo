# ADR-0002: Control plane implemented in Rust

**Status:** Accepted · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
**Corpus traceability:** Governing principle 4 ("deterministic where possible, probabilistic where valuable"); §3.19 anti-pattern "letting the generator grade itself"; SOLO pillar 04 "trust but verify".

## Context

The control plane is orchestration glue: webhooks, process supervision, LLM and
GitHub API calls, schema validation, and state transitions. Implementation will
be performed primarily by mid-tier coding models (GPT 5.6 Luna/Terra) working
from ticket-grade specs. The language choice therefore governs (a) how much
structural garbage mid-tier codegen can smuggle past validation, (b) portfolio
signal of the published artifact, and (c) implementation velocity.

## Decision

**Rust** for the entire control plane, as a single Cargo workspace under
`crates/`. Baseline toolchain policy:

- stable toolchain, pinned via `rust-toolchain.toml`
- `cargo clippy -- -D warnings` and `rustfmt` enforced in CI
- `cargo-deny` for license/advisory gating
- contracts expressed as `serde` types with `schemars`-generated JSON Schema,
  CI-checked against the published schemas in `contracts/` (normative source of
  truth and conformance process defined in `contracts/README.md`)

Key crates: `axum` (HTTP/webhooks), `octocrab` (GitHub), `tokio` (async +
subprocess supervision), `restate-sdk` (ADR-0001), `serde`/`schemars`
(contracts), `tracing` (structured telemetry).

## Rationale

1. **The compiler is a deterministic envelope around probabilistic code
   generation — the project's own thesis applied to its own construction.**
   Mid-tier models writing dynamic-language code produce plausible garbage that
   runs; the borrow checker and type system reject structurally unsound output
   before review ever sees it. `cargo check`/`clippy`/`cargo test` give
   Luna/Terra a brutally honest inner loop.
2. **The workload fits.** Nothing here needs Rust's performance, but nothing is
   hard in Rust either; the ecosystem is strong at exactly this shape of service.
3. **Portfolio signal.** An open-source governed-orchestration platform in Rust
   reads as infrastructure, not a wrapper script.
4. **Bounded blast radius of slower iteration.** The AI work happens in
   subprocess CLI agents (ADR-0003), which are language-agnostic; Rust's
   velocity tax applies only to the envelope.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| TypeScript | Rejected | Fastest ecosystem and deepest codegen training distribution, but weakest structural guarantees for mid-tier codegen and generic portfolio signal; also loses the compile-loop-as-governor narrative. |
| Go | Rejected | Reasonable middle ground, but weaker type-level contract expression (no sum types), and less distinctive signal than Rust. |
| Python | Rejected | Worst structural-guarantee profile for unattended mid-tier codegen. |

## Consequences

- Accepted cost: slower implementation than TS — planning estimate ~1.3–1.5×,
  which is an **operator guess, not a measured number**; actual Rust-vs-TS
  velocity for Luna/Terra will be measured during Phase 1 and this ADR updated
  with observed figures. Tighter specs required; some integrations need thin
  hand-rolled clients where npm would have a package.
- Dashboard (Phase 3) defaults to server-rendered Rust (`askama` + htmx) to keep
  the single-language story; a thin JS frontend is a permitted concession if UX
  demands it, confined to read-only presentation.
- Spec authoring (this role) must state type contracts explicitly; "the compiler
  will catch it" is a backstop, not a spec substitute.
