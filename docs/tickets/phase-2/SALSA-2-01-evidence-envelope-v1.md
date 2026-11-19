# SALSA-2-01: Evidence envelope v1 schema + invariant tests

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** READY
**Amended 2026-11-19 per escalation E2-01** (planning run
`01a1f5e5-0553-7aba-a020-ddf24b75ab07` held at critique): the v1 design
below is now normative — the plan and implementation transcribe it, they
do not design it.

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
### Field-level v0→v1 delta (normative — E2-01 amendment)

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
   plus execution names `code`, `review`, `fix`, `verify`. Execution
   names are valid **only when `request_type` is `"execute"`**
   (schema conditional).
4. **`stages[].stage_id` uniqueness** within an envelope is a v1
   invariant. JSON Schema cannot express it; it is enforced in
   `crates/contracts` envelope validation (see ownership below) and
   covered by a Rust rejecting test.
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
   inputs a stage consumed, completing the type contract (outputs remain
   `stages[].artifacts`, digest-only, unchanged).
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
   `artifacts` contain `approved_digest`. Cross-reference checking is
   enforced in `crates/contracts` validation with Rust tests; the ajv
   suite covers the shape and pattern rules.
10. **New optional top-level `pull_request`**:
    `{ "repo": string, "number": integer, "url": uri }` — permitted only
    when `request_type` is `"execute"` (schema conditional).
11. **New optional `outcome.escalation.disposition`**:
    `{ "text": string, "author": <principal>,
       "ruling": "approve" | "reject", "defect_digests": [digest] }` —
    the Seed 3 protocol as a schema shape (consumed by SALSA-2-14).
12. All v0 invariants carry forward verbatim (evaluators never grade
    their own work; a budget refusal cannot be recorded as success;
    terminal-outcome completeness).

### Validation ownership and persistence (normative — E2-01 amendment)

- `crates/contracts` exposes one envelope-validation entry point that
  dispatches on the declared `schema_version` (never guesses): v0
  records validate against v0, v1 against v1. Schema-expressible rules
  live in the JSON Schema files; the two non-expressible v1 invariants
  (`stage_id` uniqueness, approver≠producer cross-reference) live in
  that same entry point as code.
- The evidence store routes **both** `append` and `append_idempotent`
  through this entry point before any write. No insert path bypasses
  validation.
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
- [ ] Both `append` and `append_idempotent` validate via the single
      version-dispatching entry point; mixed-version chain verifies
      clean; no change to the evidence table or hash definition.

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
