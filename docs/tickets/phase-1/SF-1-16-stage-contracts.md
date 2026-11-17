# SF-1-16: Author the seven planning-loop stage contracts

**Sprint:** 4 · **Priority:** P0 · **Effort:** M · **Status:** DEFERRED UNTIL SF-1-03

## 1. Overview

The planning loop's stage contracts as versioned **data artifacts** — one
JSON document per stage, validating against the stage-contract schema. This
is authoring against a fixed schema, not design: every field's legal values
are already decided; budgets and models are operator-set starting points
marked as such.

## 2. Technical

Spec: `stage-contract.v0.schema.json` (sole authority on shape);
`docs/policies/risk-tiers.md` (verdict routing); ADR-0008 §2 (tool
allowlists are static contract fields) and §4 (named, content-addressed
inputs only); `.agent/` skills library (skill_ref targets).

- Seven contracts in `contracts/stages/` (new directory — **not**
  `contracts/schemas/`, which is locked): `intake-classify` (deterministic),
  `context-snapshot` (deterministic), `architect`, `critique`, `revise`,
  `happy-gate`, `tickets` (probabilistic).
- Each contract: stage name from the schema enum; kind; `verdict_spec`
  (critique/happy-gate are `go-hold` with `route_on_hold: "revise"` /
  `max_loops: 3`; others per their row — follow the schema's conditional
  requirements exactly); `skill_ref` pointing into `.agent/` with real
  content hashes (compute, don't invent); `tool_allowlist` (empty for
  direct gateway calls in P1 — no tools mounted); inputs as named,
  content-addressed artifact slots (`repomap.v1`, prior-stage outputs);
  budgets per stage (operator-provided starting numbers — a
  `BUDGETS-PROVISIONAL` marker comment is **not** legal in JSON, so a
  sibling `contracts/stages/README.md` records provisional status and
  revision discipline); `execution_plane` omitted (scheduler-owned).
- **Loop topology (ref-arch §12 Amendment A1):** `route_on_hold:
  "revise"` on both gates; a revised plan always returns to `critique`,
  never directly to `happy-gate`, and happy-gate is entered only on a
  critique GO. Sequencing is owned by the SF-1-17 workflow; the stages
  README documents the topology so contracts and workflow cannot drift
  silently.
- **Evaluator model routing (critique AND happy-gate):** both contracts'
  model/route classes must differ from `architect`/`revise`'s
  (risk-tiers independence: disjoint model sets), and both declare
  `independence: "different-model"`. The schema only *forces* non-none
  independence for happy-gate (evaluator-stage conditional); critique's
  is mandated by ref-arch §12 Amendment A1 and asserted by the
  conformance test — the architect never critiques its own plan. The
  routing table (SF-1-10) carries the actual models; the contracts pin
  the *route class*; a comment in the stages README names the
  independence requirement and points at risk-tiers.
- Conformance test (new `crates/contracts` test, not the locked ajv
  suite): every file in `contracts/stages/` validates against the
  stage-contract schema; stage names are unique; referenced skill files
  exist and hashes match.

## 3. Validation

- The conformance test above; `cargo test -p contracts` green; ajv suite
  untouched (64/64).

## 4. Acceptance criteria

- [ ] Seven contracts, all schema-valid, hashes real.
- [ ] Verdict routing matches the loop: critique HOLD → revise and
      happy-gate HOLD → revise, each bounded by `max_loops: 3`; stages
      README states revised plans always return to critique first
      (ref-arch §12 A1).
- [ ] Critique and happy-gate route classes both disjoint from
      architect/revise; both declare `independence: "different-model"`;
      the conformance test asserts both.
- [ ] Stages README records provisional budgets + revision discipline.
- [ ] Zero edits in `contracts/schemas/` or `contracts/tests/`.

## 5. Dependencies

- Blocked by: SF-1-03 (validation tooling). Blocks: SF-1-17, SF-1-18.

## 6. Cross-boundary impact

SF-1-17 executes exactly these contracts; SF-1-18 joins evidence back to
them by `stage_id`. Contract edits after merge follow the stages README's
revision discipline (version suffix, never in-place semantic change).

## 7. Permitted new dependencies

None.

## 8. Out of scope

Execution-loop stage contracts (code/review/fix/test/security-review/
package-pr — Phase 2); schema changes of any kind; inventing skills
missing from `.agent/` (if one is missing, STOP and report which).
