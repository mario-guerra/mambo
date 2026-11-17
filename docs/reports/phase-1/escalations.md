# Phase 1 escalations

Builder agents STOP and record blockers here per `AGENTS.md`. The
architect records the resolution inline; resolved entries stay for audit.

## SF-1-11 — Budget enforcement (2026-11-17) — RESOLVED

**Blocker (builder):** SF-1-11 requires admission using `expected_case_usd`
from the routing table. ADR-0006 normatively requires admission to check
`expected_case_usd × safety_factor ≤ remaining request budget`, with a
versioned `safety_factor` of 2.0, and `budgets.cost_usd ≥
expected_case_usd` for the resolved route. `config/routing.v1.toml`
contained neither field, and the ticket confines changes to
`crates/model-gateway/`, so the values could not be added without
hardcoding policy or inventing defaults.

**Resolution (architect):** correct escalation — the SF-1-10 routing table
was seeded without the admission fields ADR-0006 defines. Added
`safety_factor = 2.0` (routing-policy level) and operator-seeded
`expected_case_usd` per route (critique 0.10, architect 0.30) to
`config/routing.v1.toml`. The routing version string is unchanged: this is
initial seeding of always-required fields before any attribution rows
exist, not a recalibration. The gateway parser reads fields by name and
tolerates additions, so the change is inert until SF-1-11 consumes it.

## SF-1-12 — Intake API (2026-11-17) — RESOLVED

**Blocker (builder):** the ticket requires schema-backed 422 responses with
the validator's error list, but `jsonschema` exists only as a
dev-dependency of `contracts`; using it from `intake` was read as an
unpermitted dependency, and exposing a validator from `contracts` exceeds
the ticket's file boundary.

**Resolution (architect):** correct escalation — the allowlist was
ambiguous ("existing workspace deps" did not clearly cover promoting a
dev-only dep). Ticket amended: `jsonschema` is explicitly permitted as a
regular dependency of `intake`; the canonical schema is embedded at
compile time from `contracts/schemas/` (never retyped); the `contracts`
crate stays untouched.
