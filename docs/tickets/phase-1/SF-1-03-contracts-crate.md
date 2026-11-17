# SF-1-03: `contracts` crate — envelope types with schema conformance

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** DEFERRED UNTIL SF-1-01

## 1. Overview

Rust types for the three canonical envelopes, proven conformant to the JSON
Schemas by test — the schemas stay the single source of truth (T3, locked);
the crate is a typed view of them, never a competing definition.

## 2. Technical

Spec: `contracts/schemas/request-envelope.v0.schema.json`,
`stage-contract.v0.schema.json`, `evidence-envelope.v0.schema.json`
(read-only inputs); ref-arch §4 (`contracts` crate responsibility).

- Serde structs/enums for all three envelopes, field-for-field. Closed
  enums in the schemas (stage names, verdicts, exception kinds,
  `pre_invocation_failure` classes, accounting, acceptance basis, decision
  values…) become Rust enums with `#[serde(rename…)]` matching schema
  strings exactly. `deny_unknown_fields` everywhere the schema says
  `additionalProperties: false`.
- **Conformance tests (the heart of the ticket):**
  (a) every valid fixture in a new `crates/contracts/tests/fixtures/`
  set round-trips Rust→JSON→Rust byte-stably (serialize, validate against
  the schema with the `jsonschema` crate, deserialize, re-serialize,
  assert equality);
  (b) for each closed enum, a generated JSON instance per variant
  validates against the schema — a variant the schema rejects fails the
  build (this is the "never retype constants" rule made mechanical);
  (c) schema-driven negatives: the conditional interlocks
  (probabilistic⇒invocations unless `pre_invocation_failure`;
  refusal⇒failing verdict + zero repairs; overshoot⇒exception;
  deterministic⇒no invocations) are exercised through the Rust types where
  representable, and where the Rust type system already makes them
  unrepresentable, a test documents that with a `compile_fail` doc-test or
  a comment-free unit test constructing the nearest representable invalid
  JSON.
- Chain metadata (`seq`, `prev_record_hash`, `record_hash`) are **not**
  envelope fields (ADR-0007) — do not add them to any struct.
- Expose `schema_version` constants read from the schema files at build
  time (`build.rs` parsing the `$id`/title) or asserted equal by test —
  either way a schema version bump breaks the build loudly.

## 3. Validation

- `cargo test -p contracts` green, including all three conformance test
  families; `contracts/tests/` (the ajv suite) untouched and still 64/64.

## 4. Acceptance criteria

- [ ] All three envelopes representable; all schema enums are Rust enums.
- [ ] Round-trip + per-variant validation + conditional-interlock tests
      pass against the schema files on disk (no vendored schema copies).
- [ ] No chain-metadata fields on any envelope type.
- [ ] Zero edits under `contracts/schemas/` or `contracts/tests/`.

## 5. Dependencies

- Blocked by: SF-1-01. Blocks: SF-1-05/10/12/13/14/16.

## 6. Cross-boundary impact

Every later crate consumes these types. If any schema construct cannot be
represented faithfully, STOP and report — schema changes are operator-only.

## 7. Permitted new dependencies

`serde`, `serde_json`, `jsonschema` (dev), `uuid` (v7 feature),
`time` or `chrono` (pick one, state why in the crate docs; RFC 3339
round-trip required).

## 8. Out of scope

Database code; HTTP; schema *generation* from Rust (direction is
schema→Rust only); touching the ajv suite; OpenAPI (SF-1-12).
