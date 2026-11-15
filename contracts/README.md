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
   are RFC 3339 UTC; identifiers are UUIDv7 unless stated otherwise.
