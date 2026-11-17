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

## SF-1-12 — Intake API, second escalation (2026-11-17) — RESOLVED

**Blocker (builder):** the ticket requires the tier classifier to use
request type and declared target paths, and the risk-tier policy describes
the classifier input as changed paths plus request type. The frozen
`request-envelope.v0` schema defines each target with only `repo` and
`ref`, and `additionalProperties: false` forbids adding a paths field.
There is therefore no schema-valid source of declared/changed paths at
intake. Supplying paths would require a change to the locked schema;
deriving them from `repo`/`ref` would invent semantics not defined by the
ticket or policy and would not reliably identify the requested change.
Implementation stopped pending an architect decision on a schema-compliant
source for classifier paths or an authorized contract/ticket amendment.

**Resolution (architect):** correct escalation — the ticket, policy, and
schema genuinely disagreed, and no zero-amendment option existed. Decision
(operator-authorized): amend the schema additively rather than weaken the
policy. `request-envelope.v0` gains an optional `targets[].paths` array
(repo-relative literal paths, `minItems: 1`, no leading slash); absent
paths classify **fail-closed to T3**, so under-declaring is never
advantageous. Declared paths set the tier floor at intake; actual changed
paths observed during execution may only raise the tier (SF-1-13 ratchet),
never lower it. Changes landed by the architect: schema amendment, five
new ajv invariant cases (R11–R11e proving the change additive and the
fail-closed boundaries), `RequestTarget.paths: Option<Vec<String>>` in the
`contracts` crate, ticket §2 classifier amendment naming the source and
fail-closed rules, and the risk-tiers policy sentence updated from
"changed paths" to "declared paths (floor) + actual-path raises".
