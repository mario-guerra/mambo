# SALSA-2-04: Planning workflow writes to CAS + retroactive import sweep

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (9e3fbf1, 2026-11-20; import sweep executed, coverage 137/207)
(SALSA-2-03 merged 2026-11-20)

## 1. Overview

Defect 1: evidence envelopes reference planning artifacts by
`sha256:` digest, but the content behind those digests is written to an
ephemeral filesystem directory (`SALSA_ARTIFACT_ROOT`, pointed at
`.tmp/plan-<ticket>/artifacts/<request-id>/` by the planning harness).
The chain proves digests that nothing can dereference once the directory
is cleaned. SALSA-2-03 built the content-addressed store; this ticket
makes the planning pipeline write artifact content there instead of the
filesystem, and imports the surviving historical artifact directories so
that previously chained digests become dereferenceable again
(`Provenance::ImportedPostHoc` exists in the store for exactly this).

After this ticket: a planning run's every artifact — request snapshot,
risk tier, repomap, source context, plan revisions, critique findings,
revision diffs — is durable in Postgres, keyed by the same digest the
evidence envelope records, and `salsa artifact get <digest>` resolves it.

## 2. Technical

### Verified current state (the plan transcribes, it does not re-derive)

- `crates/orchestration/src/workflow.rs` persists artifacts via local
  helpers `put_json` (line 889) / `put_bytes` (line 893): sha256-named
  files under `config.artifact_root`. Call sites (verified by grep):
  request snapshot + risk tier (lines 475, 477), first-review findings +
  first-review diff placeholders (516, 520), revision diff (554), stage
  output (557), critique findings (572).
- `crates/context-snapshot/src/lib.rs:430` writes repomap and
  source-context bytes to `config.artifact_root` directly; their refs are
  computed by `sha256_artifact_ref`.
- One read site: `plan_revision_diff` (`workflow.rs:833`) reads the
  previous plan's content back from `artifact_root` by digest.
- `SALSA_ARTIFACT_ROOT` is required by `workflow.rs:61` and exported by
  three harness scripts: `plan-ticket.sh:179`, `live-dogfood.sh:132`,
  `live-crash-resume.sh:56`.
- SALSA-2-03 delivers `crates/artifact-store`:
  `ArtifactStore::new(sqlx::PgPool)`,
  `put(content, media_type, provenance) -> sha256:<hex>` (digest always
  derived, never caller-supplied), `get`, `exists`;
  `Provenance::{Factory, ImportedPostHoc}`; plus `salsa artifact
  put/get`.

### Normative design points

**N1 — All planning artifact persistence goes through `ArtifactStore`.**
Every write site listed above puts content with `Provenance::Factory`;
the `plan_revision_diff` read site uses `get`. The filesystem artifact
root is removed entirely: `SALSA_ARTIFACT_ROOT` config field and env var
retired, `fs::create_dir_all`/`fs::write` artifact paths deleted,
harness scripts updated to stop creating/cleaning `artifacts/` dirs.
Logical artifact references are unchanged in shape (`sha256:<64 hex>`),
and since the store derives the same SHA-256 over the same bytes, a
byte-identical stage output yields the identical digest as before —
evidence semantics and replan determinism are preserved.

**N2 — Connection.** Orchestration constructs one `sqlx::PgPool` from a
new required env var `SALSA_ARTIFACT_DATABASE_URL` (factory_writer role —
SALSA-2-03 grants it INSERT/SELECT on `artifacts`). Harness scripts
export it alongside the existing URLs, built from
`FACTORY_WRITER_PASSWORD` like the others. The pool is created once per
process and shared; do not connect per stage.

**N3 — Media types (normative).**

| Content | media_type |
|---|---|
| request snapshot, risk tier (`put_json` sites) | `application/json` |
| plan revisions (stage output of architect/revise) | `text/markdown` |
| critique/happy-gate findings, review placeholders, revision diffs | `text/plain` |
| repomap, source context | `text/plain` |
| tickets stage output | `text/markdown` |

**N4 — Crate boundary.** `context-snapshot` must not become
database-aware. Its direct `fs::write` (lib.rs:430) is replaced by
returning artifact bytes to the caller (orchestration), which persists
them via N1. Digest computation stays where it is
(`sha256_artifact_ref`); orchestration asserts the store-returned digest
equals the precomputed `artifact_ref` and fails the stage on mismatch.

**N5 — Retroactive import: `salsa artifact import <dir>`.** New CLI verb:
walks regular files directly inside `<dir>` whose file names are exactly
64 lowercase hex chars (non-matching entries are counted and skipped,
never an error), `put`s each with `Provenance::ImportedPostHoc` and
media type `application/octet-stream`, and verifies the returned digest
equals `sha256:<filename>` — any mismatch is reported per-file and makes
the exit code nonzero. Files whose digest already `exists` count as
`skipped (present)`. Summary line to stdout:
`imported=N skipped_present=N skipped_nonhex=N mismatched=N`. The verb
is idempotent by construction (CAS insert-only + exists check).

**N6 — Coverage check: `salsa artifact coverage`.** New CLI verb that
makes defect 1's closure measurable: reads every evidence envelope
(same read path/role as the existing `salsa evidence` machinery),
collects the union of `artifacts[]` digest references, and checks each
against `ArtifactStore::exists`. Output: one line per **missing** digest
(`<digest> first-referenced-seq=<n>`), then a summary
`referenced=N resolvable=N missing=N`. Exit 0 even when digests are
missing — coverage reports, it does not gate (historical loss is a
documented fact, not an error).

**N7 — Operator import runbook (docs, not code).** The exit report for
this ticket (`docs/reports/phase-2/`) documents the one-time import the
operator performs after merge: run `salsa artifact import` over each
surviving `.tmp/plan-*/artifacts/<request-id>/` directory, then
`salsa artifact coverage`, and record the permanently lost digests (if
any) verbatim. Phase-1 dogfood artifact directories that no longer exist
are expected loss; the coverage output is the authoritative record.

## 3. Validation

From `crates/`:

1. `cargo fmt --check`; `cargo clippy --workspace --all-targets -- -D
   warnings`; `cargo test --workspace`.
2. Unit/integration coverage (disposable database per the `#[ignore]`
   dev-stack pattern where a live Postgres is needed):
   - a planning stage round-trip persists via the store and the recorded
     reference dereferences to byte-identical content;
   - `plan_revision_diff` reads the previous plan from the store;
   - digest-equality assertion of N4 fails the stage on mismatch;
   - `import`: mixed directory (valid hex file, non-hex file, duplicate)
     produces the exact summary counts; corrupted file (name ≠ content
     digest) exits nonzero;
   - `coverage`: envelope referencing one stored and one absent digest
     reports exactly the absent one.
3. ajv suite from `contracts/tests` (`npm test`) stays green.
4. Live smoke (additive-only; the standing safety rule holds — no
   destructive operation against the live `factory` database, ever):
   run `salsa artifact import` over one surviving
   `.tmp/plan-salsa-2-03/artifacts/<request-id>/` directory, then
   `salsa artifact coverage`; confirm imported digests resolve via
   `salsa artifact get`.

## 4. Acceptance criteria

1. No planning-pipeline code path writes artifact content to the
   filesystem; `SALSA_ARTIFACT_ROOT` no longer appears in any tracked
   file (crates or scripts); all three harness scripts export
   `SALSA_ARTIFACT_DATABASE_URL`.
2. All seven workflow write sites and the context-snapshot write path
   persist through `ArtifactStore` with `Provenance::Factory` and the N3
   media types; the revision-diff read path uses `get`.
3. `context-snapshot` has no artifact-store (or database) dependency;
   orchestration enforces the N4 digest-equality assertion.
4. `salsa artifact import` implements N5 exactly (filters, provenance,
   verification, idempotence, summary, exit codes).
5. `salsa artifact coverage` implements N6 exactly.
6. The exit report documents the operator import runbook and, after the
   operator runs it, the recorded coverage result (N7 — report text
   prepared by the builder; the operator appends the live result).
7. DoD green: fmt, clippy `-D warnings`, workspace tests from `crates/`,
   ajv suite from `contracts/tests`.

## 5. Dependencies

SALSA-2-03 (artifact store crate, `artifacts` table, `salsa artifact`
verbs) merged to main.

## 6. Cross-boundary impact

- Evidence envelope schema untouched — references were already digests.
- SALSA-2-08 (three-way digest binding) builds on the store this ticket
  makes authoritative for planning content.
- SALSA-2-10/2-11 (execution) will reuse the same persistence pattern;
  nothing here precludes execution-artifact media types.
- The planning harness contract changes (env var swap): any operator
  notes referencing `SALSA_ARTIFACT_ROOT` are stale after this ticket.

## 7. Permitted new dependencies

- `crates/orchestration`: workspace-internal `artifact-store`, plus
  `sqlx` only if pool construction requires it directly (prefer
  constructing the pool once and passing `ArtifactStore`).
- `crates/salsa-cli`: workspace-internal `artifact-store` (already
  present from 2-03), `serde_json` if envelope parsing for `coverage`
  needs it.
- Nothing else. No new external crates beyond those already in the
  workspace graph.

## 8. Out of scope

- Execution-stage artifacts (2-10/2-11).
- Garbage collection, retention policy, or artifact deletion of any kind
  (the store is insert-only by design).
- Importing anything beyond the surviving local planning directories; no
  reconstruction of lost phase-1 artifacts.
- Changing evidence envelope structure or validation.
- Making `salsa artifact coverage` a gate (it reports; 2-08 gates).
