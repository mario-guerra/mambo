# SALSA-2-02: Execution stage contracts — code, review, fix, test

**Sprint:** 1 · **Priority:** P0 · **Effort:** S · **Status:** MERGED (820090f, 2026-11-20; E2-13 ruled)
**Dispatch mode:** *(direct)* — architect-planned per the ratified ticket
set; no factory planning run. This ticket is the plan.

## 1. Overview

The ratified Phase 2 execution loop is `code → review → fix → test`
(D3 scope; SALSA-2-11 row). Contracts land before the code that conforms
to them (phase-2 README rule), so this ticket authors the four execution
stage contracts as `stage-contract.v0` instances under
`contracts/stages/`. No workflow code is written here — SALSA-2-10
builds the runner and SALSA-2-11 the workflow that conform to these
contracts.

The frozen `stage-contract.v0` schema already contains all four names in
its `stageName` enum and already forces the governance invariants that
matter: `review` is an evaluator stage, so the schema conditional
requires it to be `probabilistic` with independence
`fresh-context | different-model`; deterministic stages are forbidden
from carrying `skill_ref`, `model_route`, or `tool_allowlist`. **No
schema change is needed or permitted** (`contracts/schemas/*` is
locked). The `contracts/stages/` directory is not locked; adding
instance files is in-bounds.

These contracts are the authoritative definition of the execution-loop
artifact vocabulary. SALSA-2-10/2-11 conform to the names declared here;
they do not rename them.

## 2. Technical

### Verified facts (sources read 2026-11-20)

- `contracts/schemas/stage-contract.v0.schema.json` `$defs.stageName`
  contains `code`, `review`, `fix`, `test`. The evaluator conditional
  covers `happy-gate`, `review`, `security-review`. The deterministic
  conditional sets `skill_ref`/`model_route`/`tool_allowlist` to
  `false` and pins `max_format_repairs` to 0.
- `crates/contracts/tests/stage_contracts.rs` (NOT locked) iterates
  every `*.json` in `contracts/stages/`, validates each against the
  schema, and verifies each `skill_ref.content_hash` equals the actual
  `sha256` of the referenced file. New contract files are picked up
  automatically.
- Skills `.agent/workflows/code.md`, `review.md`, `fix.md` exist and are
  LOCKED — contracts reference them read-only via content hash, exactly
  as planning contracts reference `critique.md` etc.
- Existing instances use placeholder template ids
  `01900000-0000-7000-8000-00000000000N` (planning used 0001–0007) and
  `request_id` `…0000`.
- E2-08 convergence wiring (ratified): evaluator stages publish a
  findings artifact and consume prior findings plus the revision diff,
  so re-reviews are scoped, not memoryless.

### Normative design points

**N1 — Four new files, no other contract touched.**
`contracts/stages/code.v0.json`, `review.v0.json`, `fix.v0.json`,
`test.v0.json`, with `stage_id` placeholders `…0008`, `…0009`,
`…000a`, `…000b` and the shared template `request_id` `…0000`.

**N2 — `code` (probabilistic, the generator).**
- `skill_ref`: `.agent/workflows/code.md` + computed sha256.
- `model_route`: `{ "tier": "codegen", "independence": "none" }`.
- `inputs`: `ticket` → `ticket.v1`; `workspace` → `workspace.v1`
  (the runner-provisioned, commit-pinned working copy — SALSA-2-10
  provides it; this contract names it).
- `expected_outputs`: `patch.v1` (git-bundle export of the agent's
  commits — the 2-10 export mechanism conforms to this name).
- `verdict_spec`: `report-only` — the generator never grades itself;
  `review` judges the patch.
- `budgets`: `wall_time_seconds` 3600, `cost_usd` 5.0,
  `max_agent_turns` 50.
- `retry`: `transport-only`, `max_attempts` 2, `max_format_repairs` 1.
- `idempotency_key`: `request:code:patch:v1`.
- `tool_allowlist`: `[]` — no MCP mounts; the agent's built-in
  file/shell capability is confined by the execution plane sandbox
  (SALSA-2-09 / ADR-0005), not by tool mounting (ADR-0008).

**N3 — `review` (probabilistic, the evaluator).**
- `skill_ref`: `.agent/workflows/review.md` + computed sha256.
- `model_route`: `{ "tier": "strong", "independence": "different-model" }`
  — adversarial review by a different model is the Phase 2 exit
  criterion's wording, and the schema conditional enforces the floor.
- `inputs` (E2-08 wiring, mirroring `critique`): `ticket` → `ticket.v1`;
  `patch` → `patch.v1`; `workspace` → `workspace.v1`;
  `prior-findings` → `review-findings.v1`; `fix-diff` → `patch-diff.v1`.
- `expected_outputs`: `review.v1`, `review-findings.v1`.
- `verdict_spec`: `go-hold`, `route_on_hold: "fix"`, `max_loops` 3.
- `budgets`: `wall_time_seconds` 900, `cost_usd` 2.0,
  `max_agent_turns` 12.
- `retry`: `transport-only`, `max_attempts` 2, `max_format_repairs` 1.
- `idempotency_key`: `request:review:findings:v1`.
- `tool_allowlist`: `[]`.

**N4 — `fix` (probabilistic, the remediator).**
- `skill_ref`: `.agent/workflows/fix.md` + computed sha256.
- `model_route`: `{ "tier": "codegen", "independence": "none" }`.
- `inputs`: `ticket` → `ticket.v1`; `workspace` → `workspace.v1`;
  `patch` → `patch.v1`; `findings` → `review-findings.v1`.
- `expected_outputs`: `patch.v1`, `patch-diff.v1` (the diff against the
  reviewed patch — what makes the next review pass scoped, per E2-08).
- `verdict_spec`: `report-only`.
- `budgets`: `wall_time_seconds` 2700, `cost_usd` 4.0,
  `max_agent_turns` 40.
- `retry`: `transport-only`, `max_attempts` 2, `max_format_repairs` 1.
- `idempotency_key`: `request:fix:patch:v1`.
- `tool_allowlist`: `[]`.

**N5 — `test` (deterministic, the arbiter).**
Running a declared test command and reading its exit code is command
execution, not model judgment — so this stage is `deterministic`, which
by schema forbids `skill_ref`/`model_route`/`tool_allowlist` (the locked
`.agent/workflows/test.md` is deliberately NOT referenced; it is an
interactive-agent skill, not a factory runner spec).
- `inputs`: `workspace` → `workspace.v1`; `patch` → `patch.v1`.
- `expected_outputs`: `test-report.v1`.
- `verdict_spec`: `pass-fail` with `route_on_hold: "fix"` and
  `max_loops` 2 — the schema permits routing fields on non-go-hold
  kinds; declaring them here makes test-failure routing contract data
  instead of a workflow-code constant. SALSA-2-11 conforms.
- `budgets`: `wall_time_seconds` 1800 (no `cost_usd`/`max_agent_turns`
  — no model runs).
- `retry`: `none`, `max_attempts` 1, `max_format_repairs` 0.
- `idempotency_key`: `request:test:report:v0`.

**N6 — Conformance coverage.** *(Amended per E2-13 ruling, 2026-11-20.)*
The existing `all_stage_contracts_validate_and_reference_hashed_skills`
test covers schema validity and skill hashes automatically, but it also
pins the expected stage-name set to the seven planning names — extend
exactly that pinned set (`expected_names` and its count assertion) to
the eleven names of the frozen v1 stage vocabulary; no other change to
the pre-existing tests is permitted. Add one
focused test to `crates/contracts/tests/stage_contracts.rs` (file is not
locked) asserting the execution-loop wiring: `review` routes HOLD to
`fix` and publishes/consumes `review-findings.v1` (E2-08); `test` routes
failure to `fix`; `code` and `fix` are `report-only`. Do not modify the
two existing tests.

### Out of scope

- **Routing-table entries.** Per SALSA-2-07's fail-closed rule, a
  same-named route is added to the routing config only when a stage is
  first dispatched — that belongs to SALSA-2-10/2-11, not here.
- Any workflow/runner code, any Rust type for these artifacts, any
  change to `contracts/schemas/*` (locked), any edit to existing
  contract instances or skills (locked).
- Artifact *schemas* for `ticket.v1`, `patch.v1`, etc. — the names are
  contract vocabulary; their content schemas are defined by the tickets
  that produce them (2-10/2-11), same as the planning artifacts.

## 3. Acceptance criteria

1. The four contract files exist at the N1 paths, validate against the
   frozen `stage-contract.v0` schema, and carry correct sha256 content
   hashes for the three referenced skills.
2. Field values match N2–N5 exactly (kinds, tiers, independence,
   inputs/outputs, verdicts, budgets, retries, idempotency keys).
3. The N6 wiring test exists and passes; the two pre-existing tests in
   `stage_contracts.rs` are green, modified only by the E2-13-ruled
   extension of the pinned stage-name set to the frozen 11-name
   vocabulary.
4. No locked file touched; no change under `contracts/schemas/` or
   `.agent/workflows/`; no model-name literal outside `config/`.
5. DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`;
   plus `npm test` from `contracts/tests` (unchanged suite stays green).

## 4. Dependencies

SALSA-2-01 (ratified dependency graph: contracts for execution stages
land after the v1 envelope that admits their names under
`request_type == "execute"`).

## 5. Permitted new dependencies

None.
