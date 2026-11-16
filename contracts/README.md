# Canonical contracts

These schemas are the factory's **primary integration boundary** (corpus
SF-DEC-002): every entry point normalizes into a request envelope, every stage
executes under a stage contract, and every material change carries an evidence
envelope.

| Schema | Purpose |
|---|---|
| `schemas/request-envelope.v0.schema.json` | Qualified intent: who wants what, under what authority, budgets, risk, and constraints |
| `schemas/stage-contract.v0.schema.json` | One bounded step: skill, inputs, budgets, retry class, and the typed verdict it must produce |
| `schemas/evidence-envelope.v0.schema.json` | What actually happened: provenance, checks, costs, decisions, outcome |

## Rules

1. **Schemas are source of truth.** Rust types in `crates/contracts` derive
   their JSON Schema via `schemars`; CI fails if the generated schema diverges
   from the published file (contract conformance test).
2. **Versioning:** `v0` is pre-stability and may break. From `v1`, changes are
   additive within a major version; breaking changes mint a new versioned file
   and a documented migration. Every instance document carries
   `schema_version`.
3. **Changing these files is a T3 action** (see `docs/policies/risk-tiers.md`):
   human plan approval + human merge approval, always.
4. Monetary values are USD decimals; durations are integer seconds; timestamps
   are RFC 3339 UTC; identifiers are UUIDv7 (version/variant enforced by regex
   pattern) unless stated otherwise.
5. **Conditional blocks are normative governance, not documentation.** The
   `allOf`/`if`/`then` conditionals encode invariants the prose used to merely
   describe: probabilistic stages must carry skill/route/allowlist/cost
   budgets; deterministic stages must not; evaluator stages (happy-gate,
   review, security-review) may never run with independence `none`; mutating
   rollout profiles require credentials; auto-merge eligibility requires a
   rollback reference. An instance that violates these **fails validation** —
   there is no "valid but non-compliant" state.
6. **Cross-schema enum sync is CI-checked.** The stage-name enum is defined in
   both `stage-contract.v0` and `evidence-envelope.v0` (`$defs/stageName`); a
   conformance test asserts the two lists are identical, so adding a stage is
   a single reviewed change that cannot drift.
