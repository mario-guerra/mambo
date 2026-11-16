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

1. **Schemas are source of truth.** Rust types in `crates/contracts` (Phase 1)
   will derive their JSON Schema via `schemars`, with a CI job failing on any
   divergence from the published files. That Rust-side conformance job does
   not exist yet — it lands with the crate and is stubbed in
   `.github/workflows/contracts.yml`. What runs **today**: the schema
   invariant suite in `tests/` (see rule 7).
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
   review, security-review) are **probabilistic by definition** and may never
   run with independence `none`; `route_on_hold` must name a real stage;
   mutating rollout profiles require credentials; auto-merge eligibility
   requires a rollback reference; an `accepted` outcome requires a recorded
   `acceptance_basis`; budget overshoot (>1.0 utilization) requires a recorded
   policy exception. An instance that violates these **fails validation** —
   there is no "valid but non-compliant" state.
6. **Cross-schema enum sync is tested.** The stage-name enum is defined in
   both `stage-contract.v0` and `evidence-envelope.v0` (`$defs/stageName`);
   the invariant suite asserts the two lists are identical, so adding a stage
   is a single reviewed change that cannot drift.
7. **The invariant suite is a committed artifact with pinned dependencies.**
   Every invariant in rule 5 is proven by positive/negative instances in
   `tests/schema-invariants.test.mjs`; `tests/policy-consistency.test.mjs`
   machine-checks `.lockedfiles` ↔ `docs/policies/risk-tiers.md` agreement.
   Dependencies are exact-pinned with a committed `package-lock.json` and
   installed via `npm ci`, so a validator upgrade can never silently change
   what these T3-locked schemas accept. Run locally: `cd tests && npm ci &&
   npm test` — this is the verification step for every contracts change.
   `.github/workflows/contracts.yml` runs the same suite on push/PR; the
   repo is currently local-only (no remote), so until it is published, CI
   enforcement is a wired-but-dormant claim and local runs are the actual
   gate. Verification claims about these schemas point at this suite, not
   at commit messages.
