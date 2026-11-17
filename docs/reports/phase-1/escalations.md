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

## SF-1-14 — Stage runner (2026-11-17) — RESOLVED

**Blocker (builder):** the ticket requires an admission-refusal test that
creates a schema-valid evidence stage record and validates it with the
`contracts` crate against the frozen evidence schema. `stage-runner` is
permitted to add only `tempfile`, `tokio`, `sha2`/`hex`, and `regex`.
The schema validator (`jsonschema`) and JSON serializer (`serde_json`) are
private dev-dependencies of `contracts`; no public validation API exists.
Constructing a `contracts::StageRecord` also needs timestamps from `chrono`,
which is not permitted for this crate. Adding any of those direct
dependencies violates the ticket dependency allowlist, while changing
`contracts` to expose validation is out of ticket scope. Please authorize
an allowlist amendment or expose a public contracts validation helper.

**Architect resolution (2026-11-17):** `chrono 0.4.45` authorized as
stage-runner dev-dependency; `serde_json`/`jsonschema` dev-deps were
already authorized in the remediation dispatch. No contracts changes.

## SF-1-17 — Planning workflow (2026-11-17) — RESOLVED

**Blocker (builder):** SF-1-17 and the binding architect decisions require
loop-bound exhaustion to produce terminal `outcome.status: "escalated"`
and to carry an escalation record containing the exhausted gate id,
iteration count, and final critique defects verbatim. The frozen
`evidence-envelope.v0` schema permits only `pending`, `accepted`,
`rejected`, and `abandoned` for `outcome.status`, and its `outcome` object
has `additionalProperties: false` with no fields for an escalation record.
Although `policy.decisions[].decision` permits `"escalated"`, moving the
required terminal status or diagnosis there would contradict the ticket's
outcome semantics and does not provide schema fields for the gate id and
iteration count. Implementing the required envelope therefore needs a
locked schema amendment or an explicit architect-approved schema-valid
mapping. Per `AGENTS.md`, implementation stopped without interpreting or
working around the conflict.

**Architect resolution (2026-11-17, operator-approved):** The schema was
frozen before ref-arch §12 Amendment A1 sharpened the loop semantics, and
the amendment was never back-propagated — the builder's reading is
correct and the gap is in the schema. Mapping escalation onto `rejected`
or `abandoned` was rejected: it falsifies the record and `abandoned`
triggers artifact garbage collection, the opposite of what a request
awaiting human diagnosis needs. Additive amendment applied to
`evidence-envelope.v0` on main: `"escalated"` added to the
`outcome.status` enum, plus an `outcome.escalation` object (`gate`,
`iterations` ≥ 1, `defects` non-empty — the ticket's diagnosis trio)
required exactly when status is `escalated` and forbidden otherwise.
`contracts` crate gains the `Escalated` variant and `EscalationRecord`
type; ajv invariant cases E14–E14g prove the change additive and the
conditional boundaries fail-closed. Process note for SF-1-19: add a
spec-amendment back-propagation check so later ref-arch amendments are
audited against already-frozen schemas before the next phase freeze.
