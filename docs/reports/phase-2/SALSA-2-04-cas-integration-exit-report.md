# SALSA-2-04 exit report — planning workflow writes to CAS + retroactive import sweep

## Outcome

The planning pipeline no longer persists stage artifacts to an ephemeral
filesystem tree. Every artifact that an evidence envelope references by
`sha256:` digest is now written to the PostgreSQL content-addressed
`ArtifactStore` (SALSA-2-03) at the moment the stage completes, inside the
same async execution path that appends the evidence record. The
`SALSA_ARTIFACT_ROOT` environment variable is gone from all crates and
harness scripts; `SALSA_ARTIFACT_DATABASE_URL` replaces it and is derived
in the harnesses from `FACTORY_WRITER_PASSWORD` exactly like the existing
writer URLs. Credentials are never printed; connection failures panic with
the error only, never the URL.

### What changed

- `orchestration::workflow`: `run_local`, `execute_stage`, and
  `plan_revision_diff` are async and take a cloneable `ArtifactStore`.
  Deterministic stage outputs (repository map, source context) are stored
  with a digest check against the value the stage itself computed; a
  mismatch is a fail-loud `DigestMismatch` error naming both digests.
  Probabilistic stage outputs, gate findings, sentinels, and plan-revision
  diffs are stored with explicit per-stage media types
  (`application/json`, `text/markdown`, `text/plain`); an unmapped stage
  is a contract error, not a silent default.
- Stage inputs are materialized from the CAS into a transient, per-stage
  scratch directory that is removed when the stage completes (`StagedInputs`
  drop guard). Nothing under that directory is an artifact of record; the
  CAS row is the only durable copy.
- `orchestration` Restate wiring: `PlanningStageService` is a struct owning
  the store; `serve` constructs one `PgPool` per process. The only runtime
  bridge left in the codebase is inside `LandedGatewayInvoker::invoke`,
  which exists solely to adapt the model-gateway client inside Restate's
  multi-thread runtime. `StageExecutionRequest` remains pure serialized
  data and never carries a pool or store (asserted by test).
- `context-snapshot` no longer writes artifact bytes to disk; persistence
  is the caller's responsibility and the returned bytes/digest contract is
  test-asserted.
- `salsa artifact import <dir>`: imports a directory of hex-digest-named
  files post hoc (provenance `imported-post-hoc`). Non-artifact names are
  skipped, already-present digests are idempotent no-ops, and a file whose
  content does not hash to its own name is reported as a mismatch and the
  command fails. Summary format:
  `imported=N skipped_present=N skipped_nonhex=N mismatched=N`.
- `salsa artifact coverage`: walks the full evidence chain through the
  canonical contract, collects every `sha256:` artifact reference, and
  reports each unresolvable reference with the sequence number that first
  cited it, plus `referenced=N resolvable=N missing=N`. The command
  succeeds even when gaps exist: it is a report, not an operational gate.
- Harness scripts (`plan-ticket.sh`, `live-dogfood.sh`,
  `live-crash-resume.sh`) export `SALSA_ARTIFACT_DATABASE_URL`, no longer
  create `artifacts/` directories, and `live-crash-resume.sh` applies the
  artifact-store migration to its throwaway database.

## Operator runbook — retroactive import sweep (pending operator action)

The live historical import was **not** performed by the builder, per
ticket constraints. The live `factory` database was not touched in any
way. The following is the operator procedure.

1. **Enumerate surviving filesystem artifact directories.** Any directory
   of the shape `.tmp/plan-*/artifacts/<request-id>/` (and the older
   `.tmp/sf-1-19/artifacts/<request-id>/` layout, if present) in the
   operator's primary checkout holds hex-digest-named artifact files from
   pre-CAS runs. At the time of writing, the primary checkout contained:
   - `.tmp/plan-salsa-2-01/artifacts/<request-id>/`
   - `.tmp/plan-salsa-2-03/artifacts/<request-id>/`
   - `.tmp/plan-salsa-2-04/artifacts/<request-id>/`
   - `.tmp/plan-salsa-2-09/artifacts/<request-id>/`
2. **Confirm the artifact-store migration is applied to the live stack**
   (`crates/artifact-store/migrations/0001_artifact_store.sql` via the
   `factory_migrate` role). The migration is additive-only: it creates the
   `artifacts` table and grants; it never drops, truncates, or rewrites
   existing data. Do not proceed until this is true.
3. **Import each directory** with the live writer URL:

   ```bash
   FACTORY_WRITER_DATABASE_URL=... salsa artifact import .tmp/plan-salsa-2-01/artifacts/<request-id>
   ```

   Repeat per directory. The command is idempotent; re-running after a
   partial import is safe. A non-zero `mismatched` count means a file's
   content no longer matches its digest name (corruption) — investigate
   before deleting anything.
4. **Run the coverage report** to see exactly which evidence-referenced
   digests remain unresolvable:

   ```bash
   FACTORY_WRITER_DATABASE_URL=... salsa artifact coverage
   ```

5. **Spot-check** a few imported digests with `salsa artifact get
   sha256:<hex>` and compare against the source files.
6. Record the results in the section below.

### Operator import results

Executed 2026-11-20 against the live stack, after the SALSA-2-04 merge
(`9e3fbf1`), with the `factory_writer` URL derived per the runbook.

- 15 surviving request directories imported across
  `.tmp/plan-salsa-2-01|2-03|2-04|2-09/artifacts/`:
  **imported=192, skipped_present=30, skipped_nonhex=0, mismatched=0**
  (per-directory summaries all zero-mismatch; re-runs idempotent by
  design).
- `salsa artifact coverage` after the sweep:
  **referenced=207, resolvable=137, missing=70.** Every missing digest
  is first-referenced at evidence seq ≤ 15 — early Phase 1/2 runs whose
  `.tmp` trees were deleted before the CAS existed. Per the
  permanent-loss statement above, these remain visible and bounded;
  nothing was fabricated.

## Permanent-loss statement

Artifact directories from runs whose `.tmp` trees were already deleted are
permanently lost. The evidence chain still names their digests, so the
loss is visible and bounded: `salsa artifact coverage` will list every
such digest with the evidence sequence that first referenced it, forever.
No tool in this ticket fabricates or backfills content for a digest it
does not have; an unresolvable reference stays unresolvable until a
byte-identical copy is found and imported.

## Live-safety constraints observed

- All database tests in this ticket create and drop disposable databases
  named per-test (`salsa_planning_test_*`, `salsa_landed_test_*`,
  `salsa_cli_*_test_*`) via the `SALSA_TEST_*_DATABASE_URL` convention.
  The live `factory` database was never reset, truncated, or mutated.
- The consistency suite creates the `artifacts` table in its fixture
  database only if absent (additive-only check against
  `information_schema`), mirroring how the live migration behaves.

## Validation notes

- Full workspace `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, and `cargo test --workspace` pass.
- All DB-backed `#[ignore]` tests were executed against a throwaway
  PostgreSQL 16 container (orchestration planning workflow ×7, landed
  stage service ×1, salsa-cli import/coverage ×2, consistency dev-stack
  ×1): all pass.
- The `live_restate` crash-resume harness test could not complete on the
  builder host because the live compose stack's Restate container holds
  ports 8080/9070, which the harness's local `restate-server` needs. This
  is a pre-existing host-port conflict, not a regression: the script ran
  through the new artifact-store migration step successfully, and the
  planning endpoint was manually verified to start, connect its artifact
  pool, and listen with `SALSA_ARTIFACT_DATABASE_URL` set. Re-run
  `crates/orchestration/scripts/live-crash-resume.sh` on a host where the
  compose stack is stopped to get the end-to-end signal.
- `git grep -n 'SALSA_ARTIFACT_ROOT'` matches nothing under `crates/` or
  any script. The only remaining occurrences in the repository are prose
  mentions inside the ticket document itself
  (`docs/tickets/phase-2/SALSA-2-04-planning-cas-integration.md`), which
  describes the variable it ordered removed; ticket documents are not a
  writable path for the builder.

## Notes for future work

- `SALSA_ARTIFACT_DATABASE_URL` is now a required planning-runtime
  variable: the endpoint fails fast at startup if it is missing or the
  pool cannot connect. Deployments must apply the SALSA-2-03 migration
  before rolling this change.
- Stage input staging is transient by design. If a future ticket wants
  zero filesystem contact for stage inputs, the stage-runner contract
  (`AttemptWorkspace::materialize`) is the seam to change.
