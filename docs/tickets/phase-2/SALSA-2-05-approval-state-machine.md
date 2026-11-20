# SALSA-2-05: Approval state machine (reserve/consume/revoke, atomic CAS-row)

**Sprint:** 1 · **Priority:** P0 · **Effort:** M · **Status:** READY (SALSA-2-01 merged; hold dispatch until SALSA-2-04 merges — both edit `crates/salsa-cli`)
(depends on SALSA-2-01 merge)

## 1. Overview

Defect 3: nothing defines what happens if an operator revokes an approval
after granting it but before the factory consumes it — today an approval
is just an evidence record (`salsa approve plan` appends a mutated copy
of the latest envelope) with no state, no revocation verb, and no
consumption step. The ratified resolution gives approvals an explicit
tiny state machine in Postgres: `reserved → consumed | revoked`, one row
per approval, both transitions by atomic compare-and-swap on that single
row, so revocation and consumption can never both win.

Defect 2's ratified protocol (durable steps + idempotent handlers keyed
by `(request_id, stage, attempt)` + evidence-as-commit) is applied here
to its first mutation surface: `consume` is an idempotent handler —
replaying a committed consumption returns the recorded result instead of
acting twice.

This ticket delivers the state machine, the CLI verbs, and the evidence
records. The *consumers* (execution dispatch) arrive in SALSA-2-11/2-12;
the three-way digest check arrives in SALSA-2-08.

## 2. Technical

### Verified current state

- `salsa approve plan <request-id> --approver <p>`
  (`crates/salsa-cli/src/main.rs:213`) reads the latest envelope for the
  request, requires outcome `pending` (or `escalated` with
  `--resolve-escalation`), mutates it to `accepted` with a
  `decisions.approvals[]` entry, and appends it. No table, no digest
  binding, no revocation.
- SALSA-2-01 (v1 envelope) replaces `decisions.approvals` with a
  top-level digest-bound `approvals[]`:
  `{ "gate": string, "approver": <principal>, "approved_digest": digest,
     "granted_at": date-time }`.
- SALSA-2-03 delivered the ADR-0009 migration runner: a new migration is
  a `crates/<crate>/migrations/<file>.sql` plus a registry entry in
  `crates/salsa-cli/src/migrate.rs` (`REGISTRY`); the
  registry-completeness test fails if the file exists unregistered.

### Normative design points

**N1 — New crate `crates/approvals`, new table, own migration.**
Approvals get their own crate and table — not the evidence crate —
because their grant profile is deliberately different: evidence and
artifacts are insert-only, while the approval row is the one place in
the factory where `factory_writer` holds `UPDATE`, scoped to exactly
this table. Migration `approvals/0001_approvals.sql` (registered in the
ADR-0009 registry):

```sql
CREATE TABLE approvals (
  approval_id     UUID PRIMARY KEY,
  request_id      UUID NOT NULL,
  gate            TEXT NOT NULL,
  approved_digest TEXT NOT NULL
                  CHECK (approved_digest ~ '^sha256:[0-9a-f]{64}$'),
  approver        TEXT NOT NULL,
  state           TEXT NOT NULL DEFAULT 'reserved'
                  CHECK (state IN ('reserved', 'consumed', 'revoked')),
  consumer_key    TEXT,
  state_changed_by TEXT,
  granted_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  state_changed_at TIMESTAMPTZ,
  CHECK ((state = 'reserved') = (consumer_key IS NULL AND state_changed_by IS NULL))
);
```

Grants: `factory_writer` gets `SELECT`, `INSERT`, `UPDATE` on this table
only; the migration's REVOKE/GRANT preamble mirrors
`artifact-store/0001`.

**N2 — Transitions are single-row CAS; no other write path exists.**
- `reserve(request_id, gate, approved_digest, approver) -> approval_id`
  — plain INSERT with a new UUIDv7.
- `revoke(approval_id, by)` — `UPDATE … SET state='revoked',
  state_changed_by=$by, state_changed_at=now(), consumer_key='revoked'
  WHERE approval_id=$1 AND state='reserved'`; zero rows affected means
  the race was lost (already consumed or already revoked) and the caller
  is told which, by reading the row after the failed CAS.
  (`consumer_key='revoked'` is a sentinel satisfying the table CHECK;
  the state column is authoritative.)
- `consume(approval_id, consumer_key) -> Consumed | AlreadyRevoked`
  — the defect-2 idempotent handler. `consumer_key` is the caller's
  durable-step identity formatted `<request_id>/<stage>/<attempt>`. CAS:
  `UPDATE … SET state='consumed', consumer_key=$key, … WHERE
  approval_id=$1 AND state='reserved'`. Zero rows affected: read the
  row — if `state='consumed'` **and** `consumer_key=$key`, return
  `Consumed` (replay of a committed step; idempotent success); if
  consumed with a different key or revoked, fail closed with the exact
  state. There is no window where revoke and consume both succeed: both
  race on one row with one atomic UPDATE each.

**N3 — Digest-bound approval grant (defect-8 discipline starts here).**
`salsa approve plan <request-id> --approver <p>` is reworked: it locates
the gated plan digest as **the single `artifacts` entry of the last
plan-producing stage (`architect` or `revise`) in the latest envelope**
— verified locating rule: every probabilistic stage record's envelope
`artifacts` is exactly `vec![output_ref]`
(`crates/orchestration/src/workflow.rs:577`), and the happy-gate record
carries the gate's own verdict output, *not* the plan, so the gate
record must not be used. The workflow invariant (happy-gate immediately
follows critique GO, which follows architect/revise) guarantees this is
the plan the gate evaluated. The CLI **prints that digest to the
approver**, inserts the `reserved` row bound to it, and appends the
approval evidence record whose v1 `approvals[]` entry carries the same
`approved_digest`. If the latest envelope has no plan-producing stage,
fail closed. An optional `--digest <sha256:…>` argument asserts
the located digest matches and fails closed on mismatch (for scripted
use). The CLI output includes the `approval_id`. The existing
pending/escalated outcome preconditions and `--resolve-escalation`
behavior are preserved.

**N4 — Revocation needs no new schema shape (decided here, not in the
plan).** `salsa approve revoke <approval-id> --by <principal>` performs
the N2 CAS and appends an evidence record reusing the existing
envelope vocabulary: outcome `escalated`, with the escalation reason
identifying the revoked `approval_id`, `approved_digest`, and principal.
Rationale: a revoked approval returns the request to
needs-human-attention; the state machine row — not the envelope — is
authoritative for consumption, and the evidence chain narrates the
event. v1 (SALSA-2-01) is frozen at merge; this ticket must not touch
`contracts/schemas/`.

**N5 — Evidence-as-commit ordering.** For both grant and revoke: the
state-machine write commits first, then the evidence record is appended.
If the process dies between the two, the row exists without its
evidence record; `salsa check consistency` for the request reports the
gap (an approval row whose grant/revocation evidence is missing) —
detection, not prevention, consistent with the defect-2 model where the
evidence append is the commit point of the *workflow step*, and the
consume path (2-11/2-12) re-reads the row, never the envelope.

**N6 — Consistency check extension.** `salsa check consistency
<request-id>` gains approval checks: every `approvals` row for the
request has a matching evidence record (grant; and revocation if
revoked) with equal digest/approver/gate, and every v1 envelope
`approvals[]` entry has a matching row. Mismatch or absence is a
reported failure. (The three-way gate=approval=consumption digest check
is SALSA-2-08, not here.)

**N7 — Connection and runtime.** Same pattern as 2-03's CLI work: pool
per command from `FACTORY_WRITER_DATABASE_URL`, explicitly closed. The
`approvals` crate exposes an async API over `sqlx::PgPool` exactly like
`artifact-store` (private pool field, `new(pool)`).

## 3. Validation

From `crates/`:

1. `cargo fmt --check`; `cargo clippy --workspace --all-targets -- -D
   warnings`; `cargo test --workspace`.
2. Disposable-database integration tests (same `#[ignore]` + unique-DB +
   teardown pattern as `artifact-store/tests/postgres.rs`; never the
   live factory database):
   - reserve → consume succeeds once; replay with the same
     `consumer_key` returns idempotent success; different key fails
     closed naming the recorded state;
   - reserve → revoke succeeds; subsequent consume fails closed with
     `AlreadyRevoked`;
   - concurrent revoke and consume on one reserved row: exactly one
     wins (spawn both, assert one success + one precise failure, and
     the row's final state matches the winner);
   - writer-role grant assertions: UPDATE allowed on `approvals`,
     still denied on `evidence_records`/`artifacts`; schema CREATE
     denied;
   - table CHECK rejects an invalid digest and an invalid state.
3. CLI unit tests: digest display + `--digest` mismatch failure; v1
   `approvals[]` entry carries the row's digest (envelope built in
   memory; no DB needed).
4. Consistency-check tests: row-without-evidence and
   envelope-entry-without-row both reported.
5. ajv suite from `contracts/tests` stays green (no schema edits — this
   is an invariant of the ticket, not just a test).
6. Live smoke: none. No live approval is granted as part of validation;
   the first live use is the SALSA-2-01-dependent dispatch flow.

## 4. Acceptance criteria

1. `crates/approvals` exists with the N1 table/migration, registered in
   the ADR-0009 registry; registry-completeness test green.
2. `reserve`/`consume`/`revoke` implement N2 exactly: single-row CAS,
   zero-rows handling, idempotent consume keyed by
   `<request_id>/<stage>/<attempt>`, no other write path.
3. `salsa approve plan` binds the approval to the happy-gate plan digest,
   displays it, supports `--digest` assertion, records the `reserved`
   row, and appends v1 approval evidence carrying the same digest.
4. `salsa approve revoke` performs the CAS and appends the N4 escalated
   evidence record; it fails closed (nonzero, exact state named) on a
   consumed or already-revoked approval.
5. `salsa check consistency` implements N6.
6. `contracts/schemas/` untouched; `factory_writer` has UPDATE on
   `approvals` and nowhere else.
7. DoD green: fmt, clippy `-D warnings`, workspace tests from `crates/`,
   ajv suite from `contracts/tests`.

## 5. Dependencies

- SALSA-2-01 merged (v1 `approvals[]` envelope shape).
- SALSA-2-03 merged (ADR-0009 migration registry) — already on main.

## 6. Cross-boundary impact

- SALSA-2-08 reads `approvals.approved_digest` for the three-way check.
- SALSA-2-11/2-12 call `consume` from their durable workflow steps with
  their step identity as `consumer_key`.
- SALSA-2-06 (identity) will validate `approver`/`--by` principals
  against `config/identity.v1.toml`; this ticket only requires the
  principal *pattern* (v1 canonical form), not membership.
- SALSA-2-14 (disposition) appends to the same escalated-evidence
  vocabulary N4 uses.

## 7. Permitted new dependencies

- New crate `crates/approvals`: `sqlx` (same feature set as
  `artifact-store`), `uuid` (v7 generation, already in the workspace
  graph), `tokio` (dev/test).
- `crates/salsa-cli`: workspace-internal `approvals`.
- Nothing else.

## 8. Out of scope

- Consuming approvals anywhere (2-11/2-12).
- The three-way digest binding check (2-08).
- Identity membership enforcement (2-06).
- Any schema change under `contracts/schemas/` (frozen; N4 decides
  revocation needs none).
- Approval expiry/TTL, multi-approver quorums, approval for anything
  other than plans (the shape supports other gates via `gate`, but no
  other gate is wired).
