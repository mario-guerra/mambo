# SALSA-2-19: Admit operator-authored provenance in the artifacts store

**Sprint:** 2 · **Priority:** P0 · **Effort:** XS · **Status:** MERGED (23059b4)
**Dispatch mode:** direct build (defect fix — found in live operator validation 2026-11-22; blocks all escalation disposition).

## 1. Defect

SALSA-2-14 added `Provenance::OperatorAuthored` (`"operator-authored"`)
to `crates/artifact-store` and `salsa escalation resolve` writes
disposition documents with it. But the applied migration
`artifact-store/0001_artifact_store.sql` constrains
`artifacts.provenance IN ('factory', 'imported-post-hoc')`, so every
`escalation resolve` fails:

```text
new row for relation "artifacts" violates check constraint "artifacts_provenance_check"
```

Observed live against request `01a2058b-c20f-7b1d-9471-03d775b97b4b`.
The round-trip test covering operator-authored provenance
(`crates/artifact-store/tests/postgres.rs`) is `#[ignore]`d (DB-gated)
and was never executed during the 2-14 build or review — it would have
failed.

## 2. Required change

1. A new migration `crates/artifact-store/migrations/0002_operator_provenance.sql`
   that extends the CHECK constraint to
   `('factory', 'imported-post-hoc', 'operator-authored')` — drop and
   re-add the named constraint `artifacts_provenance_check` in one
   statement sequence. Existing rows are untouched (purely widening).
2. Register it in the migration manifest in
   `crates/salsa-cli/src/migrate.rs` (identity
   `artifact-store/0002_operator_provenance.sql`), after 0001, following
   ADR-0009 ordering (append-only, numbered, applied under the advisory
   lock).

## 3. Acceptance criteria

1. The DB-gated artifact-store test suite (including the 2-14
   operator-authored round-trip) **executed against a disposable
   database** passes — paste the run output in the exit note. Disposable
   databases only; never the factory database.
2. A migration-path test (or extension of the existing migrate tests)
   proves 0001→0002 ordering: applying both yields a schema that accepts
   all three provenance labels and still rejects an unknown label.
3. Existing migrate baseline semantics unchanged for already-applied
   0001 (new file applies incrementally).
4. DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`; plus `npm test` in `contracts/tests`.

## 4. Out of scope

Schema/contract changes (`contracts/*` is locked and NOT authorized
here); any CLI behavior change; applying the migration to the live
factory database (operator action after merge).

## 5. Permitted new dependencies

None.
