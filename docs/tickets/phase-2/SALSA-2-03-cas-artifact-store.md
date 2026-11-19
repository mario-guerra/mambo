# SALSA-2-03: Content-addressed artifact store

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** READY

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
split, no ORM).

- New crate `crates/artifact-store` with migration
  `migrations/0001_artifact_store.sql`, applied by `factory_migrate`:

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
- Crate API (plain SQL via `sqlx`, matching the evidence crate):
  - `put(content, media_type, provenance) -> digest` — the digest is
    **computed from the bytes**, never caller-supplied, so a wrong-content
    insert is impossible by construction. Idempotent: if the digest row
    already exists, verify `size_bytes` matches and return the digest
    without writing; a size mismatch on an existing digest is a corruption
    signal and returns a distinct fail-closed error.
  - `get(digest) -> (content, media_type, provenance)` — recomputes the
    SHA-256 of the fetched bytes and fails closed on mismatch (read-side
    integrity check).
  - `exists(digest) -> bool`.
- CLI: `salsa artifact put <file> [--media-type t]` prints the digest;
  `salsa artifact get <digest> [-o file]` writes content (stdout default)
  and prints media type and provenance to stderr. Both use
  `FACTORY_WRITER_DATABASE_URL` like the existing subcommands.

## 3. Validation

- Integration tests against the dev-stack Postgres (same feature-gating
  pattern as the evidence crate): put→get round-trip byte-identical;
  digest matches an independently computed SHA-256 test vector; duplicate
  put is a no-op returning the same digest; UPDATE and DELETE as
  `factory_writer` are permission-denied; get of a row corrupted via
  `factory_migrate` fails closed.
- Live smoke: `salsa artifact put` a small file, `salsa artifact get` it
  back, `diff` clean, against the running `salsa-control-plane` stack.

## 4. Acceptance criteria

- [ ] Digest computed from content server-side in the crate; callers can
      never register bytes under a digest they claim.
- [ ] Insert-only enforced by grants (UPDATE/DELETE denied in tests), not
      by convention.
- [ ] Read-side hash verification fails closed on corrupted content.
- [ ] Idempotent duplicate put; size-mismatch-on-existing-digest is a
      distinct error.
- [ ] CLI round-trip works against the live dev stack.
- [ ] No ORM; migration applied by `factory_migrate` only.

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

## 8. Out of scope

The retroactive import sweep and planning-workflow integration (2-04);
any HTTP service surface (in-process crate is the n=1 design; service
exposure is a gap-ledger concern); retention/GC; compression;
external/object storage backends (documented upgrade path only).
