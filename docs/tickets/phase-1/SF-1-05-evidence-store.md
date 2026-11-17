# SF-1-05: Evidence store — insert-only, hash-chained

**Sprint:** 2 · **Priority:** P0 · **Effort:** L · **Status:** DEFERRED UNTIL SF-1-03, SF-1-04

## 1. Overview

The tamper-evident evidence store exactly as ADR-0007 specifies: envelopes
stored as verbatim bytes, chained by a factory-wide SHA-256 hash chain over
a gapless serialized counter, with role grants that make UPDATE/DELETE
impossible rather than impolite. This is the package's central claim made
real — implement the spec, not an interpretation of it.

## 2. Technical

Spec: ADR-0007 "Counter assignment", "Concurrency", "Hash definition",
"Grants refinement" (normative, copied into comments next to the code that
implements each); ref-arch §6 (insert-only lifecycle).

- Migrations (in `crates/evidence/migrations/`, applied by
  `factory_migrate`): `evidence_records` (`seq BIGINT UNIQUE NOT NULL`,
  `request_id UUID NOT NULL`, `prev_record_hash CHAR(64) NOT NULL`,
  `record_hash CHAR(64) NOT NULL`, `envelope BYTEA NOT NULL`, insert
  timestamp), `chain_head` (single row: `last_seq`, `last_hash`), plus
  `mint_audit` and `attribution` table stubs if SF-1-10 has not landed
  (coordinate: whichever lands second reconciles).
- **Chain metadata are store columns, not envelope fields.** The envelope
  is stored as the exact UTF-8 bytes received and never re-serialized.
- Insert path (one transaction, exactly ADR-0007): `SELECT … FOR UPDATE`
  on `chain_head`; `seq := last_seq + 1`;
  `record_hash = SHA-256(ASCII-decimal(seq) ‖ 0x0A ‖
  lowercase-hex(prev_record_hash) ‖ 0x0A ‖ envelope bytes)`; genesis
  `prev_record_hash` = 64 ASCII zeros; insert; update head. Rollback must
  roll back the head update (same transaction — no sequences, no
  `nextval`).
- Grants: `factory_writer` gets `INSERT`/`SELECT` on evidence tables and
  `UPDATE` on `chain_head` **only**. No `DELETE` anywhere; no `UPDATE` on
  `evidence_records`. `factory_migrate` owns DDL and is never used at
  runtime.
- Crate API (`crates/evidence`): `append(envelope_bytes) -> (seq,
  record_hash)`, `get_by_request_id`, `get_by_seq`, `head()`. Validation
  of envelope JSON against the schema happens **before** append via the
  `contracts` crate; invalid envelopes are rejected, never stored.

## 3. Validation

- Integration tests against the SF-1-04 Postgres (feature-gated or marked
  `#[ignore]` without it): append N envelopes concurrently from ≥8 tasks,
  assert seq is gapless 1..N and every link verifies; abort a transaction
  mid-insert, assert no gap; attempt UPDATE/DELETE as `factory_writer`,
  assert permission denied (the full conformance test is SF-1-07 — here a
  smoke version); byte-stability: stored bytes equal input bytes.

## 4. Acceptance criteria

- [ ] Hash definition implemented byte-for-byte as specified (test vector
      committed: known envelope + seq + prev → expected hash).
- [ ] Gapless under concurrency and under aborted transactions (tests).
- [ ] Writer role physically cannot UPDATE/DELETE evidence rows.
- [ ] Envelope bytes stored verbatim; schema-invalid envelopes rejected.
- [ ] No ORM — plain SQL via the permitted driver.

## 5. Dependencies

- Blocked by: SF-1-03, SF-1-04. Blocks: SF-1-06/07/08/09/12/18.

## 6. Cross-boundary impact

`verify-chain` (SF-1-06) recomputes this hash — the test vector is shared.
The stage runner (SF-1-14) and intake (SF-1-12) write through this API
only; no other crate opens a Postgres connection to evidence tables.

## 7. Permitted new dependencies

`sqlx` (postgres, runtime-tokio) **or** `tokio-postgres` + `deadpool`
(pick one, state why), `sha2`, `hex`, `tokio`.

## 8. Out of scope

External anchoring (documented upgrade path, not v1); artifact
content-addressed file store (arrives with SF-1-14); retention/GC (90-day
abandoned-request GC is post-P1); any read API beyond the four functions.
