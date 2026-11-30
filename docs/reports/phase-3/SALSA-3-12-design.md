# SALSA-3-12-01A — Revised implementation design: durable intake records

Converts the verified facts in `SALSA-3-12-discovery.md` into the sole
authorized design. Approval model per factory precedent (SALSA-3-08
decision ledger): this document is committed with the implementation
and the architect's merge review constitutes the recorded approval.
Every decision below is conclusive; no implementation choices remain
open.

## 1. Schema and migration

**Location/naming:** `crates/intake/migrations/0001_intake_records.sql`,
registry identity `intake/0001_intake_records.sql`, appended to
`REGISTRY` in `crates/salsa-cli/src/migrate.rs` (discovery §2). Applied
only via `salsa migrate`; owned by `factory_migrate` (E3-07).

**Why two tables:** the invocation id is Restate-generated and only
knowable after a send (discovery §1.3). A single row carrying both the
admission and its invocation would need either a post-dispatch UPDATE
(forbidden: append-only) or a pre-dispatch invocation id (impossible).
Split: `intake_records` (admission, written before dispatch) and
`intake_dispatches` (invocation correlation, written after Restate
acknowledges). Both are append-only.

```sql
CREATE TABLE intake_records (
    request_id          UUID PRIMARY KEY,
    ticket_digest       TEXT NOT NULL CHECK (ticket_digest ~ '^sha256:[0-9a-f]{64}$'),
    requester_principal TEXT NOT NULL CHECK (requester_principal <> ''),
    submitted_at        TIMESTAMPTZ NOT NULL,          -- envelope created_at
    risk_tier           TEXT NOT NULL CHECK (risk_tier IN ('T0','T1','T2','T3')),
    target_refs         JSONB NOT NULL,                 -- pinned repo@sha array
    policy_rule         TEXT NOT NULL CHECK (policy_rule <> ''),
    policy_decision     TEXT NOT NULL CHECK (policy_decision IN
                            ('auto-proceed','sampled-review',
                             'human-approval-required','denied','escalated')),
    disposition         TEXT NOT NULL CHECK (disposition = 'admitted'),
    admitted_at         TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX intake_records_ticket_digest_idx ON intake_records (ticket_digest);

CREATE TABLE intake_dispatches (
    request_id    UUID PRIMARY KEY REFERENCES intake_records (request_id),
    invocation_id TEXT NOT NULL CHECK (invocation_id <> ''),
    recorded_at   TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX intake_dispatches_invocation_id_idx ON intake_dispatches (invocation_id);

REVOKE ALL ON intake_records, intake_dispatches FROM PUBLIC;
GRANT SELECT, INSERT ON intake_records, intake_dispatches TO factory_writer;
```

Decisions:
- `request_id` PK = the ticket's request-identity uniqueness
  constraint; contradictory duplicates are structurally impossible.
- `ticket_digest` = `sha256:` + hex SHA-256 of the canonical
  serialization (`serde_json::to_string`) of the parsed
  `RequestEnvelope` **before** intake's mutations (tier override, plane
  override) — deterministic across clients' key ordering, captures the
  requester's submitted intent. This is the ticket identity/digest and
  the payload-identity for duplicate conflict detection; indexed for
  the W2 "already admitted?" lookup.
- `submitted_at` = envelope `created_at` (requester claim);
  `admitted_at` = server clock (ledger time).
- `risk_tier`, `target_refs`, `policy_rule`, `policy_decision` preserve
  everything the current in-memory record captures that any read path
  or audit needs (discovery §1.1, §1.4); `evidence_ref` has no writer
  and is not persisted (status reads keep returning null).
- `disposition` admits only `'admitted'` in this migration: intake
  currently writes records only for accepted requests. Refusal records
  (SALSA-3-11) extend the CHECK in a future migration.
- One invocation correlation per request (`intake_dispatches` PK);
  uniqueness races resolve by `INSERT ... ON CONFLICT DO NOTHING` then
  re-reading the authoritative row.
- Append-only enforcement: the ADR-0007 grant mechanism —
  `factory_writer` has SELECT+INSERT only, no UPDATE/DELETE/TRUNCATE
  (discovery §2); verified by a writer-role refusal test.

## 2. Store boundary and state replacement

New module `crates/intake/src/store.rs`:

```rust
pub enum IntakeStore {               // mirrors WorkflowInitiator precedent
    Memory(MemoryStore),             // test-only; production never constructs it
    Postgres(PgPool),
}
```

API (all `async`, all `Result<_, StoreError>` where `StoreError` is an
explicit string-carrying error — database failures are surfaced, never
treated as absence): `find_record`, `insert_record` (ON CONFLICT DO
NOTHING), `find_invocation`, `record_invocation` (conflict-tolerant
insert, then authoritative re-read).

- The `Mutex<HashMap>` **disappears** as production authority.
  `IntakeStore::Memory` exists solely so the non-DB unit suite keeps
  running (DoD requires `cargo test --workspace` green without
  Postgres), exactly as `WorkflowInitiator::Stub` exists for dispatch
  (discovery §1.5, §7.4). No cache layer is retained: every
  authoritative read in production hits Postgres, so absence is never
  inferred from process-local state.
- Startup: `IntakeState::from_env` additionally requires
  `FACTORY_WRITER_DATABASE_URL` (fail-closed, matching the existing
  ingress-URL handling and the orchestration env-name precedent,
  discovery §4). Constructors gain an `IntakeStore` parameter.
  `infra/compose/docker-compose.yml` intake service gains the env var
  (unlocked path; service already depends on postgres).
- Store read failures map to HTTP 500 (`ApiError::Internal`), the
  existing convention for "request store is unavailable"; they refuse
  admission and never claim a record is missing.

## 3. Admission sequence (fail-closed, persistence before dispatch)

```text
validate → parse → digest → durable duplicate check
  ├─ record exists, digest differs      → 409 Conflict (refused)
  ├─ record exists, invocation exists   → 202 with stored correlation (no dispatch)
  ├─ record exists, no invocation       → recovery: re-dispatch (same key), record invocation, 202
  └─ no record:
       classify, pin targets
       INSERT intake_records            → failure: 500, refused, NO dispatch
       dispatch to Restate              → failure: 502, record remains (recoverable)
       INSERT intake_dispatches (ON CONFLICT DO NOTHING) + authoritative re-read
       202 with the authoritative correlation
```

- "No invocation without a record" holds because the record insert
  strictly precedes the send; a record without an invocation is the
  deliberate crash/failure window, visible as disposition `admitted`
  with no dispatch row, and is healed by any re-submission (recovery
  branch). No state is permanently stranded; no history is rewritten.
- Ambiguous dispatch acknowledgement (timeout/crash after send): the
  retry owner is the submitter (re-submission) — identical to the
  current contract where a 502 invites retry. The retry re-sends the
  same workflow key; Restate's keyed-workflow semantics return the
  pre-existing invocation (2xx or 409 + `x-restate-id`, discovery
  §1.3), so duplicate execution is impossible. No W2 poller, outbox, or
  background reconciler is introduced (out of scope).
- Recovery dispatch uses the **stored** `target_refs` and `risk_tier`
  (the durable record is authoritative), not re-pinned values — a
  moving git ref between submissions cannot fork the correlation
  (discovery §1.2.6).
- The vestigial `StoredRequest.decisions` vec is replaced by the
  durable `policy_rule`/`policy_decision` columns; `WorkflowStatus` and
  the response shapes are unchanged.

## 4. Duplicate semantics (deterministic, race- and restart-safe)

Identity = `request_id`; payload identity = `ticket_digest`.

| Case | Behavior |
|---|---|
| Sequential identical re-submission | 202, byte-equivalent correlation (id, tier, target_refs, invocation_id) from Postgres; exactly one row per table; no re-dispatch once a dispatch row exists |
| Identical re-submission, record but no dispatch row (crash window) | 202 after recovery re-dispatch; exactly one dispatch row |
| Concurrent identical submissions | both conflict-tolerantly insert; Restate keys both sends to one workflow; both return the single authoritative correlation |
| Re-submission after process restart | identical to sequential (reads are durable); restart loses nothing |
| Same `request_id`, different payload (digest mismatch) | **409 Conflict**, named error, nothing written, no dispatch. Today this case is silently undetected (discovery §5), so defining it is a compatible contract addition; the 409 response is added to the in-crate OpenAPI annotations (not a frozen contract) |

## 5. Dependencies and changed paths

- `crates/intake/Cargo.toml`: add `sqlx 0.8.6` (features
  `["postgres","runtime-tokio"]`, identical to the other eight crates)
  and `sha2 0.10.9`. Both already in `crates/Cargo.lock`; **no new
  external dependency**, per the ticket's "existing Postgres stack"
  permission. Nothing else.
- Changed paths and lock classifications: discovery §6 table — all
  unlocked; no frozen contract or locked path is touched.

## 6. Tests (locations, harness, commands, assertions)

Non-DB (run in `cargo test --workspace`):
- Existing in-crate suite updated to construct
  `IntakeStore::Memory`; behavior assertions preserved.
- New in-crate unit tests: digest determinism/mismatch-409 (Memory
  store), fail-closed store-write refusal with **no dispatch attempt**
  (failing Memory store double + counting initiator), recovery
  re-dispatch when a record exists without a dispatch row.
- `registry_contains_every_workspace_migration`
  (`crates/salsa-cli/src/migrate.rs:263`) — non-ignored; proves
  registration.

DB-gated (`#[ignore]`, disposable scratch databases per the gh harness,
discovery §3; zero live-stack contact; teardown `DROP DATABASE ... WITH
(FORCE)`), new file `crates/intake/tests/postgres.rs`:
1. Migration applies in a scratch DB; constraints/indexes exist.
2. Insert + lookup round trip; request ↔ invocation ↔ ticket-digest
   correlation from a **fresh store instance** (restart durability).
3. Writer role cannot UPDATE or DELETE `intake_records` or
   `intake_dispatches` (append-only enforcement).
4. Duplicate-identity insert is conflict-tolerant: one row survives;
   `record_invocation` under conflict returns the first invocation.
5. Digest-mismatch conflict surfaces through the store lookup.
- `salsa migrate`-path application of the full registry (including
  intake/0001) is covered by the existing `#[ignore]`d runner tests
  (`crates/salsa-cli/src/migrate.rs:306+`).

Commands: `cargo test --workspace` (DoD); DB-gated:
`SALSA_TEST_ADMIN_DATABASE_URL=… SALSA_TEST_MIGRATE_DATABASE_URL=…
SALSA_TEST_WRITER_DATABASE_URL=… cargo test -p intake --test postgres
-- --ignored` (and `-p salsa-cli -- --ignored` for the migrate runner).

## 7. Explicit non-gaps and scope confirmation

- No distributed-transaction gap: Restate keyed workflows provide
  idempotent dispatch (discovery §1.3/§7.2).
- Stable request identity exists (`RequestEnvelope.id`, UUID).
- Append-only control exists and is database-enforced (grants).
- No forbidden dependency; no frozen-contract impact.
- Out of scope and untouched: W2 adapter/event-cursor schema,
  `salsa status` tooling, historical backfill, SALSA-3-03's direct
  Restate queries.
