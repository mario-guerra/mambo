# SALSA-3-12 — Durable intake records (E3-01)

**Sprint:** 3 / W1 · **Priority:** P1 · **Effort:** M · **Status:**
PROPOSED

**Depends on:** none (if SALSA-3-11 lands first, its refusal-record
decision defers to this ticket). Touches `crates/intake`, new
migration via the `salsa-cli` migration REGISTRY.

**Spec basis:** escalation E3-01
(`docs/reports/phase-3/escalations.md`): intake state, including
`IntakeRecord.invocation_id`, lives in a `Mutex<HashMap>`
(`crates/intake/src/lib.rs:62-80`, verified 2026-11-29 during
SALSA-3-03 discovery) and does not survive an intake restart; operator
tooling must query Restate `sys_invocation` directly as a workaround.

## 1. Why

The factory's front door forgets every request on restart. Request →
invocation correlation is reconstructable only from Restate internals,
`salsa status`-style listings would be empty after a bounce, and the
W2 poller (GitHub-issue intake) needs durable idempotency — "has this
issue/event-cursor already been admitted?" — that an in-memory map
cannot provide. Every other ledger in the system (evidence, artifacts,
publications, spend) is already durable in Postgres; intake is the
odd one out.

## 2. Required change

1. A durable `intake_records` table (new migration, registered in the
   `salsa-cli` migration REGISTRY, applied only via `salsa migrate`,
   owned by `factory_migrate` per E3-07 convention): request id,
   invocation id, ticket identity/digest, requester principal,
   submitted-at, admission disposition. Append-only; no updates that
   rewrite history.
2. Intake writes the record at admission as part of accepting the
   request — write failure refuses admission (fail-closed, matching
   the factory's ledger-first discipline).
3. Reads that today hit the in-memory map come from the table; the
   `Mutex<HashMap>` either disappears or demotes to a pure cache with
   the table as truth. Restarting intake loses nothing.
4. Idempotent re-submission behavior (same request identity submitted
   twice) is defined, tested, and documented — the property the W2
   poller will rely on.

## 3. Acceptance criteria

- [ ] Intake state survives an intake/process restart: a request
      admitted before a restart is fully correlatable (request id ↔
      invocation id ↔ ticket) after it, from the table alone.
- [ ] Admission-side write failure refuses the request fail-closed; no
      half-admitted state (no invocation without a record).
- [ ] Re-submission of an identical request is idempotent with a
      defined, tested outcome.
- [ ] Migration is registered in the REGISTRY (completeness test
      passes) and applies cleanly via `salsa migrate`.
- [ ] E3-01 can be flipped to FIXED citing this ticket's merge (the
      flip itself happens in the ledger, not in this ticket file).
- [ ] DB-backed tests follow the disposable-database harness
      convention (E3-06): no schema or data residue on any live stack.

## 4. Out of scope

- W2 GitHub-issue adapter and event-cursor schema (W2 defines its own
  columns/tables on top of this seam).
- `salsa status` or other new read-side tooling (W3 dashboard scope).
- Backfilling historical requests.
- Changing SALSA-3-03's direct Restate queries (they keep working).

## 5. Permitted new dependencies

None. Use the workspace's existing Postgres stack.
