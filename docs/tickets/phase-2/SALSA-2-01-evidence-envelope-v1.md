# SALSA-2-01: Evidence envelope v1 schema + invariant tests

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** READY
**Rewritten clean 2026-11-20** per the phase-2 amendment protocol. This
ticket previously carried three amendment layers (E2-01 field-level
delta, E2-03 validation ownership, E2-05 corrections); interaction
effects between layers produced the E2-07 contradiction (a field declared
"annotation-only" while the pinned ajv suite enforces `format` keywords).
This rewrite integrates every ratified amendment into a single layer and
dissolves that contradiction (see **Formats** below). No ratified
semantics are redesigned.

## 1. Overview

The execution loop needs evidence shapes that v0 cannot express: execution
stages, workspace/patch digests, digest lineage, PR references, and the
escalation-disposition artifact. Per the ratified resolution of defect 7
(`docs/architecture/execution-loop-defect-resolutions.md`): **additive
versioning, no rewrites** — a new `evidence-envelope.v1` schema lands
alongside v0; v0 stays frozen byte-for-byte forever; the chain is
version-agnostic and v0/v1 records coexist.

## 2. Technical

Spec: defect-7 resolution (normative), defect-4 resolution (digest
lineage), Seed 3 / governance finding (disposition shape), ADR-0007
(chain is content-agnostic; store validates before append).

- New file `contracts/schemas/evidence-envelope.v1.schema.json` with
  `$id` ending `evidence-envelope.v1.schema.json`. v1 is a superset of
  v0's expressive power: every v0 invariant is carried forward (evaluators
  never grade their own work; a budget refusal cannot be recorded as
  success; terminal-outcome completeness).

### Field-level v0→v1 delta (normative)

v1 is v0 plus exactly the following. Anything not listed here is
unchanged from v0. **There is no artifact identity other than the
digest**: artifacts are referenced everywhere and only as
`sha256:` + 64 lowercase hex (pattern-enforced); no `artifact_id` or
equivalent stable identifier exists anywhere in v1.

1. `schema_version`: const `"evidence-envelope.v1"`.
2. **New required top-level `request_type`**: enum `"plan" | "execute"`.
   This is the structural scope discriminator: all execution-only
   requirements below are JSON Schema conditionals keyed on it, never
   prose conventions.
3. `stages[].name`: closed enum — planning names `intake-classify`,
   `context-snapshot`, `architect`, `critique`, `revise`, `happy-gate`
   plus execution names `code`, `review`, `fix`, `test`. Execution
   names are valid **only when `request_type` is `"execute"`**
   (schema conditional).
4. **`stages[].stage_id` uniqueness** within an envelope is a v1
   invariant. JSON Schema cannot express it; it is enforced in the coded
   validator (see ownership below) and covered by a Rust rejecting test.
5. **New `stages[].actor`** (required on every `probabilistic` stage;
   optional on deterministic): object
   `{ "performer": { "kind": "model" | "human" | "service", "id": string },
      "accountable": <principal> }`.
   `performer` is what executed (e.g. a model name); `accountable` is the
   principal answerable for the output. All identity rules bind on
   `accountable`, never on `performer`.
6. **Principal canonical form** (used by `actor.accountable`,
   `approvals[].approver`, and the disposition author): lowercase string
   matching `^[a-z0-9][a-z0-9-]*(/[a-z0-9][a-z0-9-]*)?$`, compared by
   byte equality only — no aliasing, no normalization beyond the
   pattern. Membership against `config/identity.v1.toml` is enforced by
   SALSA-2-06, not this schema.
7. **New `stages[].inputs`** (optional array of digests): the artifact
   inputs a stage consumed, completing the type contract. **Delta
   change to `stages[].artifacts`:** v0 permits arbitrary strings; v1
   constrains every element to the digest pattern (`sha256:` + 64
   lowercase hex). This is an intentional v1 tightening, not an
   inherited rule.
8. **New optional `stages[].digest_lineage`**: array of
   `{ "current_digest": digest, "previous_digest": digest,
      "reason": string }` per the defect-4 resolution — any post-digest
   mutation re-digests with lineage.
9. **New optional top-level `approvals`** array:
   `{ "gate": string, "approver": <principal>,
      "approved_digest": digest, "granted_at": date-time }`.
   One approval shape for all approvals, always digest-bound (defect-8
   three-way binding); there is no separate "planning approval" variant.
   **Invariant (producers never approve their own output):** for every
   approval, `approver` ≠ the `actor.accountable` of any stage whose
   `artifacts` contain `approved_digest`. The check is plain string
   membership over `stages[].artifacts` (digest strings) — no artifact
   type or registry lookup exists or is needed. A stage without `actor`
   (deterministic) has no `accountable`, so it can never match; that is
   the intended semantics. Cross-reference checking is coded in the
   version-dispatched validator (see ownership below) with Rust tests;
   the ajv suite covers the shape and pattern rules.
   **Fate of v0 `decisions.approvals`:** v1 removes it — the top-level
   digest-bound `approvals[]` is its sole successor, and the v1
   `decisions` object defines only `sampling` (unchanged). The
   producer/approver invariant is scoped to the top-level array only.
   A v1 envelope carrying `decisions.approvals` is invalid
   (`additionalProperties` stays false). v0 records are untouched.
10. **New optional top-level `pull_request`**:
    `{ "repo": string (non-empty), "number": integer (minimum 1),
       "url": string (non-empty) }` — permitted only when `request_type`
    is `"execute"` (schema conditional). `url` carries **no `format`
    keyword** (see **Formats** below); `number` carries no bound other
    than `minimum: 1`.
11. **New optional `outcome.escalation.disposition`**:
    `{ "text": string, "author": <principal>,
       "ruling": "approve" | "reject", "defect_digests": [digest] }` —
    the Seed 3 protocol as a schema shape (consumed by SALSA-2-14).
12. All v0 invariants carry forward verbatim (evaluators never grade
    their own work; a budget refusal cannot be recorded as success;
    terminal-outcome completeness).

### Formats (verified; dissolves E2-07)

The pinned ajv suite (`contracts/tests/schema-invariants.test.mjs`)
activates `ajv-formats`, so **every `format` keyword in a schema is
schema-enforced** — there is no such thing as an "annotation-only"
format in this repository. v1 therefore uses `format` only where the
Rust typed side enforces the same lexical rule:

- `format: "date-time"` is permitted and used on v1 timestamp fields
  (e.g. `approvals[].granted_at`): the contracts crate decodes these
  through chrono RFC 3339 typed fields, so schema and store agree. This
  is existing v0 behavior carried forward.
- No new v1 field carries `format: "uri"` or any other format keyword.
  `pull_request.url` is a plain non-empty string on both sides.
- The one inherited divergence is v0's `release.pr_url`
  (`format: "uri"` schema-side; plain `Option<String>` on the Rust
  side). It is carried forward byte-for-byte as v0 reality; the v1 test
  file must not place parity assertions on it.

### Validation ownership and persistence (normative)

This section mirrors the **verified existing architecture**; follow it
exactly.

- **How v0 actually validates today (binding precedent):** runtime
  validation is typed serde decode into the `crates/contracts`
  `EvidenceEnvelope` structs plus coded invariant checks in
  `crates/evidence::validate_envelope`. There is **no runtime JSON
  Schema evaluation anywhere**; the `jsonschema` crate is a
  dev-dependency of `crates/contracts` used only by conformance tests
  that compare the Rust types against the schema files. v1 replicates
  this pattern — it does not introduce runtime schema evaluation.
- **`crates/contracts`:** add v1 typed structs (alongside, never
  replacing, the v0 types) that preserve the v1 schema's optionality
  and closed enums, with dev-test conformance against
  `evidence-envelope.v1.schema.json` in the same style as the existing
  v0 conformance tests.
- **`crates/evidence`:** the existing public `validate_envelope` (v0)
  keeps its exact signature and behavior. Add a version-dispatching
  validation step used by **both** `append` and `append_idempotent`
  before any write: peek the declared `schema_version` string, route to
  v0 or v1 typed validation accordingly, and reject any other value as
  `InvalidEnvelope`. Dispatch is by declared version only — never by
  guessing. **Version-probe placement:** `crates/evidence` has no
  direct serde dependency and gains none — the deserialize-only probe
  type (`schema_version` field only) is defined in `crates/contracts`
  (serde is available there) and imported by the evidence crate,
  decoded through the same sqlx JSON decode path `validate_envelope`
  already uses. Zero manifest changes anywhere.
  **Completeness:** v1 validation is typed decode **plus** a complete
  `validate_v1_contract` that enforces every schema-expressible rule
  serde cannot (UUIDv7 versions, principal/digest patterns, numeric
  bounds, non-empty constraints, `request_type` conditionals,
  actor-required-on-probabilistic) — mirroring the existing v0
  `validate_contract` pattern — as well as the two schema-inexpressible
  invariants (`stage_id` uniqueness, approver≠producer). Coded checks
  run after a successful typed decode, so they are categorically
  distinct from serde syntax errors by construction; **all** validation
  failures surface through the existing
  `EvidenceError::InvalidEnvelope(String)` — no new error taxonomy, no
  requirement to machine-classify failure causes. Nothing is compiled
  or loaded at initialization time, so no initialization-failure path
  exists or needs a contract.
- **Acceptance language (authorized divergence):** the Rust typed
  validator is the single normative acceptance language for the store,
  for v0 and v1 alike. The JSON Schema files are the cross-language
  contract artifact; typed decode being stricter than the schema (e.g.
  rejecting unknown enum spellings earlier) is today's v0 reality and
  is explicitly authorized. Do not build a second, schema-driven
  acceptance path into the store.
- **Parity scope and direction:** the ajv suite (`contracts/tests`)
  covers schema-expressible rules only, positively and negatively,
  against JSON fixtures. The two code-only invariants are
  Rust-test-only and are explicitly **excluded** from ajv coverage; no
  parity manifest may assign ajv outcomes to cases without a selectable
  schema and a JSON instance. For v1 fixtures: every schema-invalid
  fixture must also be store-invalid; every schema-valid fixture must
  be store-valid *except* for documented Rust-stricter divergences
  listed in the plan. The **Formats** rules above guarantee no
  ajv-stricter divergence exists on any new v1 field.
- Persistence is unchanged: the store continues to persist the exact
  serialized envelope text whose bytes the chain hash covers. v1 makes
  **no** change to the evidence table, its column types, or the hash
  definition.
- New test file `contracts/tests/schema-invariants-v1.test.mjs` covering
  every schema-expressible v1 rule positively and negatively, wired into
  the npm test chain.

### Locked-glob grant (T3, scoped)

`contracts/schemas/*` and `contracts/tests/*` are `.lockedfiles` globs.
This ratified ticket carries an explicit, scoped T3 grant to:
**create** `contracts/schemas/evidence-envelope.v1.schema.json`,
**create** `contracts/tests/schema-invariants-v1.test.mjs`, and make the
**minimal edit** to `contracts/tests/package.json` `test` script needed to
run the new file. Modifying `evidence-envelope.v0.schema.json`, any other
existing schema, or any existing test file remains forbidden. Any apparent
need to do so: STOP and escalate.

## 3. Validation

- `cd contracts/tests && npm test` — all existing 76 cases still PASS
  (zero diffs to their files) plus the new v1 cases.
- `cargo test --workspace` — contracts-crate tests prove: a valid v0
  envelope validates as v0 and is rejected as v1 only if it violates v1
  (version dispatch is by declared version, never by guessing); a v1
  envelope exercising every new field validates; each new invariant has a
  rejecting counter-case.
- Evidence-store test: appending a v1 envelope to a chain whose earlier
  records are v0 succeeds and `verify-chain` stays clean (version-mixed
  chain).

## 4. Acceptance criteria

- [ ] v0 schema and existing test files byte-identical to main.
- [ ] v1 `$id` versioned correctly; v1 carries forward all v0 invariants
      (each proven by a test).
- [ ] Every numbered item of the field-level delta implemented exactly as
      specified — no additional fields, no stable artifact identifiers.
- [ ] `request_type` conditionals enforced: execution stage names and
      `pull_request` rejected on a `"plan"` envelope (negative tests).
- [ ] Actor split present; principal pattern enforced; "producers never
      approve their own output" enforced on `accountable` with positive
      and negative tests; `stage_id` uniqueness rejected with a test.
- [ ] No new v1 field carries a `format` keyword other than
      `date-time`; `pull_request.url` accepts any non-empty string in
      both the ajv suite and the store.
- [ ] Both `append` and `append_idempotent` validate via the single
      version-dispatching step in `crates/evidence` (v0 public API
      unchanged); mixed-version chain verifies clean; no change to the
      evidence table or hash definition.

## 5. Dependencies

- Blocked by: none. Blocks: SALSA-2-02, 2-05, 2-12, 2-14.

## 6. Cross-boundary impact

Every Phase 2 crate that emits evidence emits v1. SALSA-2-05 (approvals)
and 2-14 (dispositions) consume the new shapes; the consistency checker
(extended in 2-08) reads version-aware.

## 7. Permitted new dependencies

None. (ajv is already vendored in `contracts/tests`; the contracts crate
already embeds and validates schemas.)

## 8. Out of scope

Any v0 modification; migrating or re-validating existing records;
approval/identity *enforcement* code (2-05, 2-06); the disposition CLI
(2-14); consistency-checker extension (2-08).

## Amendment 1 — stage-name vocabulary ruling (2026-11-20)

**Trigger:** The converged plan (request
`01a1f94e-8ff0-71c6-aa1c-0dea7c6fb04e`, evidence seq 30) correctly
refused to resolve a contradiction between the body's "v1 is a superset
of v0's expressive power" sentence and delta item 3's closed ten-name
stage enum, and demanded a ticket-owner ruling. This amendment is that
ruling. Per the plan-authority boundary (E2-09), the ruling lands here,
not in the plan.

**Verified facts (sources read 2026-11-20):**
- v0's `stageName` enum (`contracts/schemas/evidence-envelope.v0.schema.json`
  `$defs.stageName`; mirrored by `string_enum!(StageName …)` at
  `crates/contracts/src/lib.rs:180`) has 15 names: the 7 planning names
  `intake-classify`, `context-snapshot`, `architect`, `critique`,
  `revise`, `happy-gate`, `tickets` plus `scaffold`, `code`, `review`,
  `fix`, `test`, `security-review`, `package-pr`, `policy-decision`.
- Every live evidence record ever written uses only the 7 planning
  names (verified by `SELECT DISTINCT` over `evidence_records`).
- The ratified Phase 2 scope cut (D3, `docs/tickets/phase-2/SCOPE.md`,
  operator-ratified 2026-11-19) defines the execution workflow as
  exactly `code → review → fix → test`; the SALSA-2-11 row in
  `docs/tickets/phase-2/README.md` matches. The frozen
  `stage-contract.v0` schema's `stageName` enum contains `test` (not
  `verify`), and a CI conformance test asserts the stage-contract and
  evidence-envelope stage vocabularies stay consistent.

**Ruling (normative; overrides conflicting body prose):**

1. v1 **intentionally narrows** the stage-name vocabulary. The v1
   `stages[].name` closed enum is exactly these 11 names:
   - planning: `intake-classify`, `context-snapshot`, `architect`,
     `critique`, `revise`, `happy-gate`, `tickets`;
   - execution: `code`, `review`, `fix`, `test`.
   (Correction 2026-11-20, same day, pre-consumption: this ruling
   originally read `verify`, transcribed from a defective SALSA-2-02 row
   title in the phase-2 README. The operator-ratified D3 scope and the
   frozen stage-contract.v0 vocabulary both say `test`; ratified senior
   documents govern. `verify` appears nowhere in any frozen contract.)
   Delta item 3 is amended to include `tickets` among the planning
   names; its conditional is unchanged (execution names valid only when
   `request_type` is `"execute"`).
2. The four dropped v0 names (`scaffold`, `security-review`,
   `package-pr`, `policy-decision`) are Phase 0 speculative vocabulary
   superseded by the ratified Phase 2 execution loop. No evidence record
   has ever used them, and no Phase 2 ticket defines a stage contract
   for them. A future phase that needs a new stage name bumps the
   envelope version; names are never added to a frozen schema.
3. **Precedence rule:** the "superset of v0's expressive power"
   sentence in the body refers to v1 carrying forward every v0
   *invariant* (evaluator independence, budget-refusal, terminal-outcome
   completeness), not to accepting every v0-valid document. Where the
   numbered field-level delta conflicts with general carry-forward
   prose, **the numbered delta governs**. v0 records remain valid under
   v0 forever; v1 claims no backward document-acceptance obligation.

**Plan interaction:** the converged plan's Phase 0 step 1 names this
amendment as its external prerequisite; the authorized decision-maker is
the ticket owner (architect, ratified by the operator with the plan).
The exact vocabulary and compatibility rule to transcribe into the
schema, AJV fixtures, V1 Rust enum, and coded `request_type` validation
is ruling item 1 above.
