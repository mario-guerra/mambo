# SALSA-3-25-01 exit note — scratch migration parity

## Implementation

SALSA-3-25-01 restores the named execution-consistency test's scratch schema
parity with the live `salsa migrate` registry. The pinned base was
`a48f630e435e741921d7450ed7fb7f312a37eddc`. The final implementation commit
is the single commit identified by `git log -1 --format=%H`, following the
adjacent phase-3 exit-note convention for an artifact committed in that same
commit.

The harness migration loop now includes
`crates/gh/migrations/0002_publication_target.sql` immediately after
`crates/gh/migrations/0001_credential_audit.sql` at
`crates/salsa-cli/src/main.rs:4447-4448`. The live registry gives those same
migrations that order at `crates/salsa-cli/src/migrate.rs:42-47`.

## Source inspection and list disposition

Inspected before editing:

- Named gated test and its scratch-database lifecycle at
  `crates/salsa-cli/src/main.rs:4361-4600`.
- Live registry at `crates/salsa-cli/src/migrate.rs:12-57`.
- Both required GH SQL migrations at
  `crates/gh/migrations/0001_credential_audit.sql` and
  `crates/gh/migrations/0002_publication_target.sql`.
- Every `crates/salsa-cli/**` occurrence of `include_str!`, scratch PostgreSQL
  setup, `0001_credential_audit.sql`, and `0002_publication_target.sql`.
- Adjacent phase-3 exit notes and `.lockedfiles` before the edit and again
  before commit preparation.

The affected list is the inline loop in `src/main.rs:4439-4450`. Other
scratch-schema lists were inspected. `tests/closure_flow.rs:100-108` already
includes both GH migrations in the required order and provisions a different
closure-flow schema. `tests/runs_cli.rs:135-138` and the shared helper at
`src/main.rs:4315-4338` contain no GH migration and do not create the named
test's schema. No additional list creates the affected execution-consistency
schema.

## Gated validation

A disposable PostgreSQL 15 instance was initialized under `/tmp`, bound to
`127.0.0.1:15990`, and configured with isolated `factory_migrate` and
`factory_writer` roles. The test created a uniquely named
`salsa_cli_execution_test_*` database owned by `factory_migrate`, applied its
inline migration loop through the migrate role, exercised it through the
writer role, and dropped it with `WITH (FORCE)`. Its zero-residue query returned
`0`, and the temporary instance was stopped after validation. The instance was
not the live factory database and no credential value is recorded here.

From `crates/`, the exact gated invocation was:

```sh
SALSA_TEST_ADMIN_DATABASE_URL=postgres://sandbox@127.0.0.1:15990/postgres \
SALSA_TEST_MIGRATE_DATABASE_URL=postgres://factory_migrate@127.0.0.1:15990/postgres \
SALSA_TEST_WRITER_DATABASE_URL=postgres://factory_writer@127.0.0.1:15990/postgres \
cargo test -p salsa-cli execution_consistency_cli_validates_result_tree_bindings_end_to_end -- --ignored
```

Result: `1 passed; 0 failed; 0 ignored; 112 filtered out` for the named test.

## Definition of Done

Run from `crates/` after the repair:

| Command | Result |
|---|---|
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | green, 0 failures |

The final diff changes only `crates/salsa-cli/src/main.rs` and this exit note.
No migration SQL, live registry, dependency manifest, lockfile, protected
path, test gating, or production behavior changed.
