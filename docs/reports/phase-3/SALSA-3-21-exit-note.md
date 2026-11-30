# SALSA-3-21 — Exit note: persist the declared ticket path at intake admission

**Builder ref:** `092508f11667e54f52940727696730c2ab3caf8e` (branch
`build/salsa-3-21`), implemented in one commit per the SALSA-3-21
implementation plan.

## Discovery gate (SALSA-3-21-02)

The merged discovery (`docs/reports/phase-3/SALSA-3-21-discovery.md`)
was produced at `65ee747b`. The delta verification
(`docs/reports/phase-3/SALSA-3-21-02-discovery.md`) re-verified every
cited seam directly at `092508f1`: the only differences between the
refs are two documentation files (the discovery report itself and one
ticket status line), so every `file:line` citation holds byte-for-byte.
**Result: GO — zero drift, no escalation.** Implementation was gated on
that report.

## Modified files

| File | Change |
|---|---|
| `crates/intake/migrations/0002_declared_ticket_path.sql` | new — `ALTER TABLE intake_records ADD COLUMN declared_ticket_path TEXT;` nullable, no default, no backfill, no constraint, no grant, no index |
| `crates/salsa-cli/src/migrate.rs` | one `EmbeddedMigration` entry, identity `intake/0002_declared_ticket_path.sql`, registered directly after `intake/0001_intake_records.sql` (last in REGISTRY order) |
| `crates/intake/src/store.rs` | `IntakeRecord.declared_ticket_path: Option<String>`; `RECORD_COLUMNS`, the single admission INSERT (ninth bind, `ON CONFLICT (request_id) DO NOTHING` unchanged), and `record_from_row` updated as one mapping |
| `crates/intake/src/lib.rs` | `lint_plan_ticket` now returns `Result<String, ApiError>` — a verbatim clone of the canonical `targets[0].paths[0]` value it already resolves; captured only in the existing plan-only branch as `Some(path)`, `None` for every other request type; plus one new unit test |
| `crates/intake/tests/postgres.rs` | harness applies `0001`+`0002`; fixture gains `declared_ticket_path: None`; verbatim round-trip + non-plan NULL test; historical-row NULL test; duplicate test reinforced with a rival declared path |
| `crates/intake/tests/lint_refusal_postgres.rs` | harness migration list gains `0002` (the store now selects the column) |
| `docs/reports/phase-3/SALSA-3-21-02-discovery.md` | new — delta-verification report (gate) |
| `docs/reports/phase-3/SALSA-3-21-exit-note.md` | this note |

No other store, HTTP surface, refusal contract, dispatch semantics,
idempotency behavior, FK behavior, frozen schema, locked file, manifest,
or lockfile was touched. `git diff` over `crates/**/Cargo.toml` and
`crates/Cargo.lock` is empty.

## Migration identity and order proof

`REGISTRY` (`crates/salsa-cli/src/migrate.rs`) ends:
`…, intake/0001_intake_records.sql, intake/0002_declared_ticket_path.sql`.
The registry-completeness test
(`registry_contains_every_workspace_migration`) enforces the file ↔
registry pairing and passes; the gated
`migration_runner_applies_baselines_and_rejects_drift_atomically`,
`migration_refuses_on_managed_table_ownership_skew`, and
`migration_path_widens_artifact_provenance_after_applied_0001` ran the
full REGISTRY (including `0002`) against a disposable scratch database
through the SALSA-3-13 ownership preflight: **3 passed, 0 failed**.

## Test evidence (scratch database: throwaway `postgres:16` container on `127.0.0.1:15997`, factory role topology, removed after the run)

`cargo test -p intake --test postgres -- --ignored` — **6 passed, 0 failed**:

- `declared_ticket_path_round_trips_verbatim_and_non_plan_rows_are_null`
  — a deliberately non-normalized path
  (`docs/tickets/./SALSA-3-21  persist path.md`) round-trips
  string-for-string; a `None` record stores SQL `NULL`
  (`declared_ticket_path IS NULL` asserted directly) and decodes as
  `None`.
- `rows_admitted_before_0002_read_back_with_a_null_declared_ticket_path`
  — applies `0001` only, inserts a genuine old-shape row, then applies
  `0002`, and reads the row through the current mapping:
  `declared_ticket_path == None`. Historical rows need no backfill.
- `duplicate_writes_are_first_writer_wins_and_never_mutate_history` —
  reinforced: the rival duplicate now also carries a different declared
  path and still mutates nothing (full-record equality with the
  original).
- `admission_records_round_trip_and_survive_a_store_restart`,
  `schema_refuses_orphan_dispatches_and_malformed_records`,
  `the_writer_role_cannot_update_or_delete_admission_history` — green,
  unchanged semantics.

`cargo test -p intake --test lint_refusal_postgres -- --ignored` —
**1 passed, 0 failed**: a lint-refused plan still returns HTTP 422 and
leaves zero rows in `intake_records`, `intake_dispatches`,
`model_gateway_attribution`, `evidence_records`, and
`model_gateway_daily_spend`, and zero ingress deliveries (AC3).

In-process (ungated, runs in `cargo test --workspace`):
`plan_admissions_record_the_declared_ticket_path_and_others_record_none`
— a plan admission records exactly `Some("docs/tickets/ok.md")` (the
lint seam's `targets[0].paths[0]`), an `implement` admission records
`None` (AC2 scratch leg; non-plan NULL). All pre-existing admission,
idempotency, refusal, and byte-oracle tests pass unmodified.

## Quality gates (from `crates/`)

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — **579 passed, 0 failed, 90 ignored**
  (the ignored tests are the DB/infra-gated suites; the relevant ones
  were run explicitly above).
- ajv suite (`contracts/tests`, `npm test`) — **71 + 71 + 48 + 5
  passed, 0 failed** across the four suites; contracts unchanged.

Known pre-existing, unrelated gated failure: `salsa-cli`'s
`execution_consistency_cli_validates_result_tree_bindings_end_to_end`
fails at the base ref `092508f` as well (`column "target" does not
exist`) because its private harness applies `gh/0001` without
`gh/0002_publication_target.sql` while the SALSA-3-08 code reads the
`target` column. Not caused by, coupled to, or fixed by this ticket.

## Operator step left open (parent AC1)

The live factory database was **not** touched. The operator must run
the existing `salsa migrate` (via `FACTORY_MIGRATE_DATABASE_URL`)
against the live database; the run will apply
`intake/0002_declared_ticket_path.sql` after the ownership preflight
and leave every pre-existing row with `NULL declared_ticket_path`.
Live post-migration admission evidence (the next real plan admission
carrying its ticket path) is supplemental — a bonus per AC2, not a
gate — and does not affect the code-correctness evidence above.
