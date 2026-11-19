# SALSA-2-01: Evidence envelope v1 schema + invariant tests

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** READY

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
- v1 additions:
  - Execution stage kinds (`code`, `review`, `fix`, `verify`) with the
    same stage-record discipline as planning stages.
  - Digest fields for workspace trees and patch artifacts
    (`sha256:` + 64 lowercase hex, pattern-enforced), including a digest
    **lineage** pair (`previous_digest`, `reason`) for any post-digest
    mutation per the defect-4 resolution.
  - A PR reference object (repo, number, url) for the terminal record of
    an execution request.
  - An **escalation disposition** object: plain-language disposition text,
    disposition author principal, ruling (`approve` | `reject`), and the
    digest list of the defects dispositioned — the Seed 3 protocol as a
    schema shape (consumed by SALSA-2-14).
  - New schema-level invariant (sibling of evaluator≠producer):
    **producers never approve their own output** — an approval actor must
    differ from the stage actor that produced the approved artifact.
- New test file `contracts/tests/schema-invariants-v1.test.mjs` covering
  every new invariant positively and negatively, wired into the npm test
  chain.
- `crates/contracts` exposes v1 validation alongside v0 (same API shape,
  version selected by the record's declared `schema_version`). The
  evidence store's append path continues to validate before append and
  now dispatches on declared version.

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
- [ ] Execution stage kinds, digest + lineage fields, PR reference, and
      escalation-disposition shape present and pattern-enforced.
- [ ] "Producers never approve their own output" enforced at schema level
      with positive and negative tests.
- [ ] Store append dispatches validation on declared `schema_version`;
      mixed-version chain verifies clean.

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
