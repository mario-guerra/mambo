# SALSA-3-21 — Persist the declared ticket path at intake admission

**Sprint:** 3 / W3 · **Priority:** P1 · **Effort:** S · **Status:**
PLANNED (discovery merged 74558b4; implementation re-plan pending)

**Depends on:** none (extends SALSA-3-12's store at the SALSA-3-11
seam). Touches `crates/intake` (one migration + the admission write)
and `docs/reports/phase-3/`.

**Spec basis:** discovery escalation E1,
`docs/reports/phase-3/SALSA-3-17-discovery.md` §6.2 and §11; `SCOPE.md
§W3` (runs index and spend roll-ups are keyed by ticket).

## 1. Why

The identity of the work — which ticket a run executes — is read at
admission and then thrown away. Discovery for SALSA-3-17 proved the
declared ticket path is not durably persisted anywhere: intake stores
only `repo@sha` pins in `target_refs`
(`crates/intake/src/lib.rs:362-378`), evidence envelopes carry the same
pins, and the request envelope is never stored. Consequently the runs
index cannot name the ticket a run belongs to and spend cannot be
rolled up per ticket — the two things the W3 dashboard exists to show.
The fix is one column written at a seam that already holds the value:
the SALSA-3-11 lint seam reads `targets[0].paths[0]` during admission.

## 2. Required change

1. A new registered intake migration adding a nullable
   `declared_ticket_path` text column to `intake_records`. Nullable
   because history cannot be backfilled (the value was never stored);
   no default, no rewrite of existing rows, no change to existing
   constraints or grants.
2. `IntakeState::submit` persists the declared ticket path — the same
   value the SALSA-3-11 lint already resolves and reads during
   admission — into the new column as part of the existing
   first-writer-wins record insert. No new write path: the same single
   INSERT, one more column.
3. Plan requests only (the lint seam's existing scope); other request
   types leave the column NULL.
4. The idempotency, FK, and persist-before-dispatch semantics of
   SALSA-3-12 are unchanged; the column is additive.

## 3. Acceptance criteria

1. [ ] `salsa migrate` applies the new migration against the live
   factory database through the SALSA-3-13 ownership preflight (exit
   note shows the run); pre-existing rows have NULL
   `declared_ticket_path`.
2. [ ] A post-migration plan admission writes the declared ticket path
   (scratch-database test asserting the inserted row; live evidence in
   the exit note from the next real admission is a bonus, not a gate).
3. [ ] Refused admissions (lint failure, policy refusal) write no row
   at all, exactly as before (existing fail-closed tests still green).
4. [ ] No change to the HTTP surface, refusal contracts, dispatch
   semantics, or any other store.
5. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`;
   ajv suite green from `contracts/tests`.
6. [ ] Exit note in `docs/reports/phase-3/`.

## 4. Out of scope

- Backfilling ticket paths for existing rows (the data never existed).
- Reading or displaying the column (SALSA-3-17/3-18/3-19 consume it).
- Persisting the full request envelope or any other new field.
- Changes to `target_refs` semantics or evidence envelopes (frozen
  schema).
- Multi-path or non-plan request handling beyond leaving NULL.

## 5. Permitted new dependencies

None.
