# MAMBO-3-64 — gh DB-gated test harnesses must apply every migration

**Sprint:** 3 · **Priority:** P2 · **Effort:** S ·
**Status:** MERGED (`9eee135`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** none.

**Spec basis:** `crates/README.md` disposable-database convention
(E3-06); defect flagged by the MAMBO-3-48 lane (2026-12-08).

---

## 1. Why — two credentialed suites fail on a missing column

The DB-gated harnesses in `crates/gh/tests/credential_store.rs` and
`crates/gh/tests/publication.rs` apply only
`gh/migrations/0001_credential_audit.sql` to their scratch databases
and never `0002_publication_target.sql` (a gap dating to SALSA-3-08,
which added the migration without updating the harnesses). Both suites
fail with `column "target" of relation "publication_records" does not
exist` when run with credentials. The failures are invisible to
`cargo test --workspace` because the suites are `#[ignore]`d, so the
credentialed tier has silently rotted.

## 2. Required change

1. The scratch-database setup in both harnesses applies **every** SQL
   file in `gh/migrations/` in filename order, instead of a hard-coded
   single file — so future migrations cannot re-open this gap.
2. Any assertions stale against the post-0002 schema are updated to the
   current schema (no assertion weakened: coverage of the pre-0002
   behavior must survive under the current schema).
3. If other DB-gated harnesses in the workspace hard-code a single
   migration file, list them in the commit body; fixing them is in
   scope only for the `gh` crate.

## 3. Acceptance criteria

1. [ ] `cargo test -p gh --test credential_store -- --ignored` and
   `cargo test -p gh --test publication -- --ignored` pass against a
   live scratch Postgres (`MAMBO_TEST_*_DATABASE_URL` env per
   `crates/README.md`).
2. [ ] The harness migration step is directory-driven (filename-order
   application of `gh/migrations/*.sql`), with a unit-level test or
   assertion that more than one migration file was applied.
3. [ ] The disposable-database rules still hold: scratch DB per test,
   never the `factory` database, zero-residue check intact.
4. [ ] Full DoD green.

## 4. Out of scope

- New migrations or any schema change.
- Promoting these suites out of the `#[ignore]`d credentialed tier.
- Harnesses outside `crates/gh`.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green,
plus the two credentialed suites named in AC1.

## 7. Commit

Exactly one commit: `MAMBO-3-64: gh DB-gated test harnesses apply all
migrations in order`. No trailers.
