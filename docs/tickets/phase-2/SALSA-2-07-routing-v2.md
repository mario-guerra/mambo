# SALSA-2-07: Routing v2 — per-stage routes, per-route reasoning effort, budget defaults

**Sprint:** 1 · **Priority:** P1 · **Effort:** S · **Status:** READY
**Dispatch mode:** *(direct)* — architect-planned per the ratified ticket
set; no factory planning run. This ticket is the plan.

## 1. Overview

Phase 1 ships a routing policy (`config/routing.v1.toml`) with two
model-tier route classes (`critique` for the strong tier, `architect` for
the standard tier) and a provider that hardcodes
`"reasoning_effort":"low"` into every request body. Phase 2 ratified two
changes that both require a routing-version bump, so they land together
as one bump (D1; Seed 2 item 4):

1. **Per-stage routes.** Each probabilistic stage gets its own route key,
   named after the stage. This gives admission (ADR-0006 mechanism 1)
   per-stage `expected_case_usd` estimates and lets the operator retune
   any single stage without touching the others.
2. **Per-route `reasoning_effort`.** Promoted from a hardcoded provider
   literal to an optional per-route config field. **Operator ruling
   (2026-11-19): the default stays `low`; the operator reserves the right
   to raise effort per route if low-effort output quality proves
   insufficient.** Config, not code, is what makes that cheap.

The bump also records the ratified **per-request budget defaults**
(planning $5, execution $15 — D1) as config data in the same versioned
policy file, so later tickets (SALSA-2-12's `salsa plan` verb, the
execution dispatch path) consume a single economic-policy source instead
of scattering constants.

Behavior after this ticket is otherwise identical to today: same models,
same prices, same safety factor, all efforts `low`.

## 2. Technical

### Normative design points

**N1 — New policy file `config/routing.v2.toml`; v1 deleted.**
`version = "routing.v2"`, `safety_factor = 2.0` (unchanged). Five routes,
one per probabilistic stage contract in `contracts/stages/` (verified:
`architect`, `critique`, `happy-gate`, `revise`, `tickets` are
probabilistic; `intake-classify` and `context-snapshot` are deterministic
and have no `model_route`):

| Route key | Copies model + price card + `min_useful_output_tokens` from v1 route | `expected_case_usd` |
|---|---|---|
| `architect` | `architect` (standard tier) | 0.30 |
| `revise` | `architect` | 0.30 |
| `tickets` | `architect` | 0.30 |
| `critique` | `critique` (strong tier) | 0.10 |
| `happy-gate` | `critique` | 0.10 |

Model identifiers and per-token prices are transcribed verbatim from
`config/routing.v1.toml` (they are intentionally not repeated in this
ticket: tracked files outside `config/` must never contain the routing
model identifiers — the `source_conformance` test enforces this). Carry
over the v1 file's operator comments about seeded estimates and the
strong-tier deployment note. `config/routing.v1.toml` is deleted in the
same commit; git history is its archive. `config/` is not in
`.lockedfiles` (verified).

**N2 — `reasoning_effort` field.** Each route MAY set
`reasoning_effort = "low" | "medium" | "high"`. Absent means `low`.
Any other value is a parse error (`RoutingError::Invalid`). In
`routing.v2.toml`, no route sets the field explicitly except as a
commented example — the operator ruling keeps all stages at `low`.

**N3 — `Route` carries the effort; the provider stops hardcoding it.**
`model_gateway::routing::Route` gains `pub reasoning_effort: String`
(normalized, validated at parse). `OpenAiCompatibleClient::complete`
(currently `crates/model-gateway/src/provider.rs:87` hardcodes
`"reasoning_effort":"low"`) takes the effort as a parameter and encodes
the route's value into the request body. The gateway passes
`route.reasoning_effort` at its single `complete` call site.

**N4 — `orchestration::route_class` routes by stage name.**
`crates/orchestration/src/lib.rs:286` currently maps
`ModelTier::Strong → "critique"`, `ModelTier::Standard → "architect"`,
and errors for `Cheap`/`Codegen`/`None`. New behavior: any contract with
`model_route: Some(_)` routes to the class named by the stage's contract
name (`contract.name.as_str()`); contracts with `model_route: None` keep
the existing "no gateway route" error. A stage whose name has no route in
the table fails at lookup with the existing
`RoutingError::UnknownRouteClass` — fail-closed, no tier fallback.
Execution-stage routes (SALSA-2-02's contracts) are added to the table by
the ticket that first dispatches them, not here.

**N5 — Request budget defaults as config data.** `routing.v2.toml` gains:

```toml
[request_budget_defaults]
planning_usd = 5.0
execution_usd = 15.0
```

`RoutingTable` parses the table (required in v2; both fields required,
finite, positive) and exposes accessors
(`planning_budget_default_usd()`, `execution_budget_default_usd()`).
Nothing else consumes them yet: `plan-ticket.sh`'s existing
`PLAN_BUDGET_USD` default (5.0) already matches and stays as-is;
SALSA-2-12 is the consumer. This ticket only makes the ratified numbers
canonical, versioned, and machine-readable.

**N6 — Reference updates (exhaustive; verified by grep).** All tracked
references to the v1 file or version string move to v2:
- `crates/orchestration/src/lib.rs:236` — default path join.
- `crates/model-gateway/tests/gateway.rs:63` — table load;
  line 168 asserts `routing_table_version == "routing.v1"` → `"routing.v2"`.
- `crates/model-gateway/tests/source_conformance.rs:18` — table load.
- `crates/model-gateway/src/budget.rs:153` — `include_str!` path.

The `SALSA_ROUTING_TABLE_PATH` env override is unchanged. Attribution
rows written after this ticket carry `routing_table_version =
"routing.v2"`; historical rows keep `"routing.v1"` (the column is a
string; no migration).

## 3. Validation

From `crates/`:

1. `cargo fmt --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace` — includes the updated gateway integration
   tests and `source_conformance` (which now loads v2 and still scans the
   repo for model identifiers outside `config/`).
4. New/updated unit tests in `model-gateway`:
   - parse accepts a route without `reasoning_effort` and defaults `low`;
   - parse accepts each of `low`/`medium`/`high`;
   - parse rejects an unknown effort value;
   - parse rejects a missing/invalid `request_budget_defaults` table;
   - budget-default accessors return 5.0 / 15.0 for the shipped file;
   - the provider request body contains the route's effort (existing
     body-construction coverage extended, not a new HTTP test).
5. Updated orchestration test coverage: `route_class` returns the stage
   name for a probabilistic contract and errors for a contract without
   `model_route`.
6. ajv suite from `contracts/tests` (`npm test`) — unchanged, must stay
   green (fail-fast DoD).

No live-stack smoke is required: the next live planning run (SALSA-2-01
rerun) exercises v2 end-to-end.

## 4. Acceptance criteria

1. `config/routing.v2.toml` exists with `version = "routing.v2"`, five
   per-stage routes seeded per N1, a `request_budget_defaults` table per
   N5, and no behavioral change to models, prices, or safety factor;
   `config/routing.v1.toml` is deleted.
2. `reasoning_effort` is a validated optional per-route field defaulting
   to `low`; the provider request body uses the route's value and the
   hardcoded literal is gone from `provider.rs`.
3. `route_class` maps probabilistic stages by contract name per N4; no
   tier-based mapping remains.
4. All v1 references listed in N6 are updated; no tracked file outside
   `config/` names a routing model identifier (`source_conformance`
   green).
5. `RoutingTable` exposes the two budget-default accessors with the
   ratified values.
6. DoD green: fmt, clippy `-D warnings`, full workspace tests from
   `crates/`, ajv suite from `contracts/tests`.

## 5. Dependencies

None (parallel-safe with every other wave-1 ticket; touches only
`config/` and `crates/{model-gateway,orchestration}`).

## 6. Cross-boundary impact

- **Stage contracts are frozen and untouched** — per-stage routing keys
  off `contract.name`, which already exists. `model_route.tier` remains
  in contracts as declared intent; after this ticket the table, not the
  tier, selects the model.
- SALSA-2-12 consumes `planning_usd` for the `salsa plan` verb; the
  execution dispatch path (2-11) consumes `execution_usd`.
- Any future stage (e.g. SALSA-2-02's `code`/`review`/`fix`/`verify`)
  requires a same-named route added to the table before first dispatch —
  fail-closed at route lookup until then.

## 7. Permitted new dependencies

None. (The toml/serde machinery already in `model-gateway` suffices.)

## 8. Out of scope

- Adding execution-stage routes (lands with the ticket that dispatches
  those stages).
- Raising any `reasoning_effort` above `low` (operator prerogative,
  config-only, exercised on evidence of insufficient quality).
- Price or `expected_case_usd` recalibration (ADR-0006: waits for 20
  completed stages per class).
- Consuming budget defaults anywhere (SALSA-2-12 / execution path).
- Supporting a `minimal` effort value (whitelist is extended when the
  operator needs it).
- Any compose/service changes.
