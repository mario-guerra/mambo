# SF-1-12: Intake API — `POST /requests`, `GET /requests/{id}`, tier classifier

**Sprint:** 3 · **Priority:** P0 · **Effort:** M · **Status:** DEFERRED UNTIL SF-1-03, SF-1-05

## 1. Overview

The factory's single external surface for Phase 1: accept a request
envelope, classify its risk tier deterministically, pin targets, start the
planning workflow, and report status + evidence reference. Deliberately
small (ref-arch §5) — resist every urge to grow it.

## 2. Technical

Spec: ref-arch §5 (API surface), §6 (target pinning);
`request-envelope.v0.schema.json`; `docs/policies/risk-tiers.md`
(classifier inputs: changed paths + request type; `.lockedfiles` globs ⇒
T3).

- `crates/intake` + axum service: `POST /requests` validates the body
  against the request-envelope schema via the `contracts` crate (reject
  422 with the validator's error list — never a hand-rolled message),
  assigns nothing the schema says the requester owns, and is the **only**
  place `execution_profile`-requested planes could be overridden
  (scheduler-owned per stage-contract schema; P1 pins `linux-container`).
- **Tier classifier (deterministic):** pure function over (request
  `type`, declared target paths): any target matching a `.lockedfiles`
  glob ⇒ T3; otherwise per the risk-tiers table. Reads `.lockedfiles`
  itself at startup (single source; no mirrored glob list in code). The
  classifier result and its rule id are recorded as the first policy
  decision (`policy.decisions[0]`, via SF-1-13 types).

  **Amendment (2026-11-17, architect) — declared-path source:** declared
  target paths come from the request envelope's `targets[].paths`
  (optional array added to `request-envelope.v0` by same-date schema
  amendment; repo-relative literal paths, no globs). Fail-closed rules,
  all recorded with their rule id: a target with **no** `paths` ⇒ T3; a
  path that is not a clean repo-relative path (absolute, `.`/`..`
  segments, or backslashes) ⇒ T3; otherwise match each declared path
  against `.lockedfiles` globs ⇒ T3 on any hit; else per the risk-tiers
  table. Declared paths set the tier **floor** only — mid-flight tier
  raises from actual changed paths remain SF-1-13 ratchet behavior and
  are out of scope here.
- **Target pinning:** resolve each target repo ref to `repo@sha` at
  intake (`target_refs`); for P1 the target is a local checkout path +
  `git rev-parse` — no GitHub API, no network.
- Start the planning workflow (SF-1-17) via Restate's idempotent
  invocation keyed on request `id` — duplicate POSTs with the same id
  return the same request, not a second workflow.
- `GET /requests/{id}`: status (from workflow state), tier, and — once
  evidence exists — the evidence reference (request id + content hash,
  the same reference format ADR-0007 defines; never a link into the
  store).
- AuthN: single operator bearer token from env; constant-time compare;
  401 without it. Loopback bind only.

## 3. Validation

- Schema-invalid request → 422 with validator errors; valid request →
  202 + id; duplicate id → idempotent; classifier table-driven tests
  (every risk-tiers row + a `.lockedfiles`-glob hit forcing T3); pinning
  test against a fixture git repo.

## 4. Acceptance criteria

- [ ] Both endpoints implemented, loopback-only, bearer-authenticated.
- [ ] Validation delegated to the schema; zero duplicated constraints.
- [ ] Classifier reads `.lockedfiles` (no copied globs) and is covered by
      a table-driven test derived from the risk-tiers table.
- [ ] Idempotent submission proven by test.
- [ ] OpenAPI document emitted from code for the two endpoints.

## 5. Dependencies

- Blocked by: SF-1-03, SF-1-05 (+ SF-1-13 types for decisions; SF-1-17
  invocation wired when it lands — until then, a feature-flagged stub).
  Blocks: SF-1-17, SF-1-19.

## 6. Cross-boundary impact

The OpenAPI document versions with the envelope schemas (ref-arch §5).
Any future endpoint addition is an ADR-level decision, not a ticket
decision.

## 7. Permitted new dependencies

`axum`, `tower`, `utoipa` (OpenAPI), `subtle` (constant-time compare),
plus existing workspace deps.

**Amendment (2026-11-17, architect):** `jsonschema` is additionally
permitted as a regular dependency of `intake`. The schema-backed 422
validation this ticket requires has no other compliant path: `jsonschema`
exists in the workspace only as a dev-dependency of `contracts`, and
hand-rolled validation messages are explicitly forbidden above. Embed the
canonical schema at compile time from `contracts/schemas/` (e.g.
`include_str!`) — never a retyped copy. The `contracts` crate itself
stays untouched.

## 8. Out of scope

GitHub webhooks (Phase 2); any mutation of targets; TLS (loopback);
multi-user auth; rate limiting; the dashboard.
