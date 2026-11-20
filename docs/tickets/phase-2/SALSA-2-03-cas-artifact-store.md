# SALSA-2-03: Content-addressed artifact store

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** READY
**Amended 2026-11-19 per escalation E2-02** (planning run
`01a1f5ec-7209-7c9b-a3b5-670ef92cb836` held at critique): the design
points below are now normative — the plan and implementation transcribe
them, they do not design them.
**Amended 2026-11-20 per escalation E2-09** (ratified plan
`01a1f681-96ac-7e2f-a31f-739e5414f91e` rejected at operator
ratification): this ticket previously asserted an "existing migration
flow" that does not exist, forcing the plan to invent one. The migration
application mechanism is now decided by **ADR-0009** (`salsa migrate`),
and this ticket delivers its first implementation. Edits are integrated
inline per the amendment protocol (no third layer).

## 1. Overview

The CAS is the shared mechanism behind the ratified resolutions of
defects 1, 5, and 8: an insert-only, content-addressed store in the
existing Postgres instance. Anything the factory produces or consumes
across a stage boundary is written here and referenced everywhere else
only by digest. Evidence records digests; the chain proves the evidence;
the CAS makes the digests dereferenceable.

## 2. Technical

Spec: defect-resolutions preamble + defect 1 (normative), ADR-0007 grant
discipline (mirrored), SF-1-05 store conventions (migration layout, role
split, no ORM), ADR-0009 migration mechanism (normative).

- New crate `crates/artifact-store` with migration
  `migrations/0001_artifact_store.sql`, applied by `factory_migrate` via
  `salsa migrate` (ADR-0009):

  ```sql
  CREATE TABLE artifacts (
    digest      TEXT PRIMARY KEY
                CHECK (digest ~ '^sha256:[0-9a-f]{64}$'),
    content     BYTEA  NOT NULL,
    size_bytes  BIGINT NOT NULL,
    media_type  TEXT   NOT NULL,
    provenance  TEXT   NOT NULL
                CHECK (provenance IN ('factory', 'imported-post-hoc')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
  );
  ```

- Grants: `factory_writer` gets `INSERT`/`SELECT` only — no `UPDATE`, no
  `DELETE`, enforced by role grants exactly as the evidence store does.
  `factory_migrate` owns DDL and is never used at runtime.

### Normative design points (E2-02 amendment)

- **Media-type validation lives in Rust only.** The crate validates
  `media_type` (non-empty, no whitespace, no control characters,
  `type/subtype` shape) before any write *and after every read*, so a
  `get` can never emit stored control characters to the CLI's stderr
  metadata. The DB CHECK on `media_type` is at most a simple regex
  (`media_type ~ '^[!-~]+/[!-~]+$'`); it duplicates no Rust whitespace
  semantics (no `btrim`), and Rust validation is the single source of
  truth.
- **`put` verifies persisted bytes before returning.** After insert (or
  on finding an existing row), `put` reads the row back, recomputes the
  SHA-256 of the persisted bytes, and returns the digest only if it
  matches. Duplicate `put` is thereby verified by full byte comparison
  through the digest, not by `size_bytes` — there is **no**
  `ExistingSizeMismatch` variant or any error for states the validation
  order makes unreachable.
- **Error surface (exact):** `InvalidMediaType`, `DigestMismatch`
  (read-back or `get` verification failure — the only corruption
  signal), and transparent `sqlx` errors. Nothing else.
- **Concurrency:** the real race is two writers inserting the same new
  digest concurrently. `put` uses
  `INSERT … ON CONFLICT (digest) DO NOTHING` followed by the read-back
  verification above, so both writers converge on the same verified row.
  The deterministic test spawns **two concurrent `put` calls of the same
  previously-absent content** and asserts both return the same digest
  and exactly one row exists.
- **Corruption tests touch only an isolated fixture.** The
  corrupted-read test uses a dedicated fixture table (same shape,
  created and mutated via `factory_migrate` in the test), never the
  production `artifacts` table.
- **Fixture mechanics (normative — E2-06 amendment).** The corruption
  test must exercise the real production read/validation code while the
  production `artifacts` table is never mutated. The mechanism is a
  **disposable database**: the test creates a uniquely named database,
  the migrator role applies the production migration there, corruption
  is seeded via the migrator connection, and a writer-role
  `ArtifactStore` pool pointed at that database performs the reads.
  Grants in the disposable database: `GRANT USAGE ON SCHEMA` plus
  table-level SELECT/INSERT to the writer role; schema `CREATE` must be
  absent (asserted in the test). Teardown: every pool attached to the
  disposable database is explicitly `close().await`ed, then `DROP
  DATABASE` runs from an administrative connection attached to a
  different maintenance database. No configurable table names, no
  search-path tricks, no test seams inside production code.
- **CLI integration:** the `salsa` CLI drives async database work through
  its existing tokio runtime, but it does **not** currently depend on
  `sqlx` (it uses `tokio-postgres`; `verify-chain` reaches `sqlx` only
  inside the evidence crate). The `salsa artifact` and `salsa migrate`
  subcommands construct a `sqlx::PgPool` directly — the permitted
  `sqlx` dependency addition below covers this. Every CLI-created pool is
  explicitly closed before its command returns. No new runtime machinery,
  no blocking-bridge crate.
- **Migration runner (normative — ADR-0009, E2-09 amendment).** This
  ticket delivers the `salsa migrate` subcommand exactly as ADR-0009
  specifies: an embedded ordered registry (identity `<crate>/<filename>`
  + `include_str!` content) covering the two existing migrations
  (`evidence/0001_evidence_store.sql`,
  `model-gateway/0001_model_attribution.sql`) and the new
  `artifact-store/0001_artifact_store.sql`; a
  `factory_schema_migrations` state table created by the runner
  (`identity` PK, `sha256`, `applied_at`, `applied_by`); one dedicated
  connection holding a session-scoped advisory lock
  (`pg_advisory_lock`) for the entire invocation, all work on that
  connection; one transaction per migration (migration + registry row
  together); fail-closed on sha256 drift of an applied identity;
  `--baseline <identity>...` records only the explicitly named
  registered identities as applied without executing them (operator
  assertion, refusing unknown or already-recorded identities; no
  baseline-all mode exists — E2-10). Connects via
  `FACTORY_MIGRATE_DATABASE_URL`. A workspace test asserts every
  `crates/*/migrations/*.sql` file is registered. The plan transcribes
  this mechanism; it does not redesign it, and it does not introduce
  Compose services or shell entrypoints for migration.
- **Store conventions** (mirrors the evidence crate exactly): migrations
  in `crates/artifact-store/migrations/`, applied by `factory_migrate`
  via `salsa migrate` (ADR-0009); role topology unchanged
  (`factory_migrate` DDL-only, `factory_writer` INSERT/SELECT);
  integration tests use the same dev-stack feature-gating pattern as
  `crates/evidence`.

- Crate API (plain SQL via `sqlx`, matching the evidence crate):
  - `put(content, media_type, provenance) -> digest` — the digest is
    **computed from the bytes**, never caller-supplied, so a wrong-content
    insert is impossible by construction. Idempotent and verified as
    specified above.
  - `get(digest) -> (content, media_type, provenance)` — recomputes the
    SHA-256 of the fetched bytes and fails closed on mismatch (read-side
    integrity check); re-validates `media_type` before returning.
  - `exists(digest) -> bool`.
- CLI: `salsa artifact put <file> [--media-type t]` prints the digest;
  `salsa artifact get <digest> [-o file]` writes content (stdout default)
  and prints media type and provenance to stderr. `-o` creates the file
  with `File::create_new` (no clobber, atomic by the OS primitive) and
  errors if the path exists. Both use `FACTORY_WRITER_DATABASE_URL` like
  the existing subcommands.

## 3. Validation

- Integration tests against the dev-stack Postgres (same feature-gating
  pattern as the evidence crate): put→get round-trip byte-identical;
  digest matches an independently computed SHA-256 test vector; duplicate
  put is a verified no-op returning the same digest; two concurrent puts
  of the same absent content both succeed with one resulting row; UPDATE
  and DELETE as `factory_writer` are permission-denied; corrupted-read
  fails closed (isolated fixture table only); invalid media types
  rejected on write and on read.
- Migration-runner tests (disposable database, same isolation mechanics
  as the corruption fixture): `salsa migrate`'s library path applies all
  registered migrations to a fresh database and a second run is a no-op;
  sha256 drift of an applied identity fails closed applying nothing;
  `--baseline` with named identities records exactly those without
  executing DDL, and refuses unknown or already-recorded identities.
  Registry-completeness test: every `crates/*/migrations/*.sql` is
  registered.
- Live smoke: `salsa migrate --baseline
  evidence/0001_evidence_store.sql
  model-gateway/0001_model_attribution.sql` once against the existing
  dev database (records the two hand-applied migrations), then
  `salsa migrate` (applies `artifact-store/0001_artifact_store.sql`),
  then `salsa artifact
  put` a small file, `salsa artifact get` it back, `diff` clean, against
  the running `salsa-control-plane` stack.

## 4. Acceptance criteria

- [ ] Digest computed from content server-side in the crate; callers can
      never register bytes under a digest they claim.
- [ ] Insert-only enforced by grants (UPDATE/DELETE denied in tests), not
      by convention.
- [ ] Read-side hash verification fails closed on corrupted content;
      `put` read-back verification before returning.
- [ ] Idempotent duplicate put verified by digest; error surface exactly
      as specified (no unreachable variants).
- [ ] Media-type validation in Rust on write and read; DB CHECK carries
      no duplicated whitespace semantics.
- [ ] Dual-writer empty-key race test present and deterministic.
- [ ] CLI round-trip works against the live dev stack; `-o` never
      clobbers an existing file.
- [ ] No ORM; migration applied by `factory_migrate` only, via
      `salsa migrate` per ADR-0009 (registry, session-scoped advisory
      lock on one dedicated connection, per-migration transaction,
      sha256 drift fail-closed, idempotent re-run, selected-identity
      `--baseline`).

## 5. Dependencies

- Blocked by: none. Blocks: SALSA-2-04, 2-08, 2-10.

## 6. Cross-boundary impact

SALSA-2-04 wires the planning workflow to `put` and performs the
retroactive import sweep (provenance `imported-post-hoc` exists in the
CHECK constraint from day one for it). SALSA-2-10 exports git bundles via
`put`. SALSA-2-08's three-way digest check dereferences via `get`.
Evidence envelopes reference CAS digests but the evidence crate never
depends on this crate (one-way boundary: consumers hold both handles).

## 7. Permitted new dependencies

For `crates/artifact-store`: `sqlx` (postgres, runtime-tokio), `sha2`,
`hex`, `tokio` — the same families the evidence crate already uses, same
versions as the workspace.

For `crates/salsa-cli`: `sqlx` and `sha2` at the same workspace versions
(the CLI currently uses `tokio-postgres` and cannot construct a
`sqlx::PgPool`; the artifact subcommands and the migration runner both
require one). No other additions.

## 8. Out of scope

The retroactive import sweep and planning-workflow integration (2-04);
any HTTP service surface (in-process crate is the n=1 design; service
exposure is a gap-ledger concern); retention/GC; compression;
external/object storage backends (documented upgrade path only); any
Compose wrapper service for `salsa migrate` (ADR-0009 permits one later;
this ticket must not add it).
