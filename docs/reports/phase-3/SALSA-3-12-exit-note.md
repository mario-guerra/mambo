# SALSA-3-12 exit note — durable intake records (E3-01)

Builder exit report. Companion documents: `SALSA-3-12-discovery.md`
(sub-ticket 01, read-only discovery) and `SALSA-3-12-design.md`
(sub-ticket 01A, revised design). This note records what was actually
built, the semantics that are now binding, the evidence, and the honest
limitations.

## What was built

1. **Migration `intake/0001_intake_records.sql`**
   (`crates/intake/migrations/0001_intake_records.sql`), registered in the
   salsa-cli migration REGISTRY (`crates/salsa-cli/src/migrate.rs`); the
   non-ignored completeness test verifies the registration. Two
   append-only tables owned by `factory_migrate` (E3-07 convention):
   - `intake_records` — one immutable row per admitted request: request
     id (PK), `ticket_digest` (`sha256:` + 64 hex, CHECK-enforced),
     requester principal, requester-claimed `submitted_at`, risk tier,
     resolved `target_refs` pins (JSONB), policy rule + decision,
     `disposition` (CHECK `= 'admitted'` until a later migration widens
     it), ledger-time `admitted_at`.
   - `intake_dispatches` — one immutable invocation correlation per
     request, FK-bound to `intake_records`. The invocation id is
     Restate-generated and only knowable after a send, so correlation is
     a second append-only row rather than an UPDATE.
   - `REVOKE ALL ... FROM PUBLIC; GRANT SELECT, INSERT ... TO
     factory_writer` — admission history is physically append-only for
     the runtime role (ADR-0007 grant style).

2. **Durable store boundary** (`crates/intake/src/store.rs`):
   `IntakeStore::{Postgres, Memory}` with `find_record`, `insert_record`
   (conflict-tolerant), `find_invocation`, `record_invocation`
   (first-writer-wins, returns the authoritative correlation). `Memory`
   is test-only, mirroring the `WorkflowInitiator::Stub` precedent;
   production configuration (`from_env`) always builds `Postgres` from
   `FACTORY_WRITER_DATABASE_URL` (lazy pool, no startup connection).

3. **Admission rewrite** (`crates/intake/src/lib.rs`): the
   `Mutex<HashMap>` and `StoredRequest` are **gone** — no cache variant
   was kept; the table is the only truth. The submit path is now:
   validate → digest the canonical submitted envelope → durable duplicate
   check → classify/pin → **insert the admission record** → authoritative
   re-read → dispatch → record the invocation correlation. A record-write
   failure refuses the request with HTTP 500 before any dispatch
   (fail-closed; no invocation without a record). `GET /requests/{id}`
   reads from the store. Vestigial in-memory state (`decisions`
   write-only vector, never-written `evidence_ref`) was replaced by the
   durable policy columns / a constant-null response field, documented in
   the design note.

4. **Wiring**: the intake service in `infra/compose/docker-compose.yml`
   gains `FACTORY_WRITER_DATABASE_URL` (runtime writer role, same URL
   shape the planning endpoint already uses); it already depended on the
   healthy postgres service.

## Idempotency semantics (binding for the W2 poller)

`ticket_digest` = `sha256:` + hex over the canonical `serde_json`
serialization of the **parsed envelope as submitted**, computed before
intake's tier/plane overrides — stable across client JSON key ordering.
For a re-submitted request id:

| Case | Behaviour |
|---|---|
| Identical payload, invocation recorded | Idempotent HTTP 202 with the stored correlation; no second dispatch decision is invented — Restate keys the workflow by request id. |
| Identical payload, record exists but no invocation (crash/failure window) | Recovery: re-dispatch the same workflow key using the **stored** tier and target pins (a moved git ref between submissions cannot fork the correlation), then record the correlation. First recorded correlation wins under a race. |
| Same id, different digest | Refused with HTTP 409 (`already admitted with a different payload`); the original record is untouched. |
| Concurrent first submissions | `ON CONFLICT DO NOTHING` + authoritative re-read: both callers converge on the first writer's record and the first recorded invocation. |
| Process restart between submissions | No behavioural difference — all decisions read the durable store. |

## Test evidence

DoD from `crates/` (toolchain 1.100.0): `cargo fmt --check`,
`cargo clippy --workspace --all-targets -- -D warnings`, and
`cargo test --workspace` all green at commit time.

- **Unit (no database, always run)** — `crates/intake/src/lib.rs`:
  admission stores the durable record and correlation; identical
  re-submission is idempotent-202; record-write failure returns 500 (not
  502) against a deliberately unreachable ingress, proving no dispatch
  was attempted, and leaves nothing readable; unreachable-ingress
  dispatch failure leaves exactly a record without a correlation; an
  identical re-submission through a fresh process state over the same
  store recovers it; a conflicting payload is refused 409 with the
  original intact; the dispatched envelope still carries the
  scheduler-owned plane decision.
- **Database-gated (`#[ignore]`d, E3-06 pattern)** —
  `crates/intake/tests/postgres.rs`, disposable scratch databases via
  `SALSA_TEST_{ADMIN,MIGRATE,WRITER}_DATABASE_URL`, created with
  `OWNER factory_migrate` and dropped `WITH (FORCE)`: migration applies;
  insert/read round trip and fresh-store restart durability; duplicate
  insert is first-writer-wins and the correlation race has one winner;
  the FK refuses orphan dispatch rows and the CHECKs refuse malformed
  digests and non-`admitted` dispositions; `factory_writer` cannot
  UPDATE, DELETE, or TRUNCATE either table.

## Deferred live evidence

- The live `salsa migrate` apply against the `factory` database happens
  **post-merge** by the operator; `salsa migrate` remains the only path
  that applies migrations to real databases (E3-06/E3-07). No DDL was
  executed against any live database during this build.
- The database-gated suite was **not executed** in this environment (no
  database access was available, and none was needed); it compiles and is
  env-gated exactly like the existing gh suite. First live run: operator
  invocation against a disposable Postgres with the compose role
  topology.

## Honest limitations

- `GET /requests/{id}` now answers 200/pending for an
  admitted-but-undispatched request (previously a failed initiation left
  a 404). This is the designed recovery window made visible, not an
  accident; the dispatch gap heals on identical re-submission.
- Duplicate detection is digest-equality over the canonical
  serialization: a semantically identical payload serialized with
  different *values* (e.g. a reordered `targets` array) is a different
  ticket and will 409. This is intentional strictness.
- `intake_records.disposition` only admits `'admitted'`; refusals
  (SALSA-3-11 interplay) are not recorded yet and need a follow-up
  migration to widen the CHECK.
- The authoritative-re-read after insert adds one SELECT per admission;
  acceptable at intake rates and simpler than RETURNING-based detection
  across both store variants.
