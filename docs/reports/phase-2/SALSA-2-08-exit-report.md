# SALSA-2-08 Exit Report — Three-way digest binding (gate = approval = consumption)

Builder exit report for ticket
`docs/tickets/phase-2/SALSA-2-08-three-way-digest-binding.md`, implemented
against the on-chain-approved plan (digest
`sha256:fe82a6036dedc688ffaf75f3eea64565dbc74843417b1cc99cc462b80d247022`)
with the plan's Phase-0 blocking escalation resolved by the binding E2-18
T3 ruling (`docs/reports/phase-2/escalations.md`): the consumption
narration is an additive optional `consumptions[]` amendment to
`evidence-envelope.v2`, with locked-path authorization covering exactly
`contracts/schemas/evidence-envelope.v2.schema.json` and
`contracts/tests/`.

## 1. What was built

### Contracts (E2-18 locked-path authorization — exact grant, nothing else)
- `contracts/schemas/evidence-envelope.v2.schema.json`: optional top-level
  `consumptions` array (sibling of `approvals`); each entry is exactly
  `{approval_id (uuidv7 $ref), gate, approved_digest (digest $ref),
  consumer_key, consumed_at (RFC3339 date-time)}` with
  `additionalProperties: false` and all five properties required. v2
  records without `consumptions` remain valid; v0/v1 schema files are
  byte-untouched.
- `contracts/tests/schema-invariants-v2.test.mjs`: extended the existing
  v2 suite in place (no new file, therefore no `package.json` edit under
  the grant): C1–C10 consumption conformance cases (valid entry, absence
  valid, empty array valid, each missing field invalid, unknown entry
  field invalid, malformed digest/uuid/timestamp invalid, v1 rejects
  `consumptions`), and the existing v1/v2 parity check (G1) now masks the
  two authorized v2 additions.

### Rust: contracts crate
- `EvidenceConsumptionV2` typed entry (`deny_unknown_fields`) and the
  optional `consumptions: Option<Vec<EvidenceConsumptionV2>>` field on
  `EvidenceEnvelopeV2`, keeping the Rust model in lockstep with the
  schema.

### Rust: approvals crate (N1 — digest-asserting consume)
- `consume(approval_id, consumer_key, asserted_digest) ->
  Result<ConsumeResult>`: the asserted digest is enforced **inside** the
  single-row CAS UPDATE predicate (`AND approved_digest = $3`) — no
  read-then-write window. Zero-row classification order: not-found →
  `AlreadyRevoked` → `DigestMismatch{approved_digest, asserted_digest}`
  (names both digests, row left `reserved`) → idempotent replay
  (`ConsumeOutcome::Replayed`, same consumer key AND same digest) → lost
  race fails closed. Replay with a different digest is a
  `DigestMismatch`, not a replay.
- `ConsumeResult{approval, outcome}` / `ConsumeOutcome::{Consumed,
  Replayed}` so callers can distinguish first consumption from replay.

### Rust: evidence crate (N4 — narration, E2-18 binding semantics)
- `EvidenceStore::append_consumption(request_id, entry)`: event-scoped
  serialization via the global `chain_head FOR UPDATE` row lock (every
  append already serializes on it — a durable uniqueness point) plus a
  per-`approval_id` advisory lock; under the locks the request's records
  are scanned with `declared_consumptions` and the call is
  **append-or-return**: no record → append a minimal v2 narration
  envelope; matching record (same gate, digest, consumer key —
  `consumed_at` may differ) → return the existing narration unchanged;
  same `approval_id` with any differing field →
  `EvidenceError::ConflictingConsumption`, fail closed.
  `append_idempotent` is NOT reused (per E2-18 rule 4).
- `validate_v2_contract` now validates `consumptions[]` (shape, canonical
  digest/uuid/principal-free fields, within-envelope `approval_id`
  uniqueness); v0/v1 validation untouched, and a v1 record carrying
  `consumptions` stays invalid.
- `ConsumptionNarration{seq, record_hash, entry, appended}` tells the
  caller whether this call narrated or an earlier one did.

### Rust: orchestration crate (N2 — the blessed consume-through-CAS path)
- `orchestration::consumption::consume_verified(approvals, artifacts,
  evidence, approval_id, consumer_key, asserted_digest)`: (a) verifying
  CAS `get` first — absence/corruption fails closed before any state
  transition (`ArtifactMissing` / store error); (b) N1 digest-asserting
  consume; (c) narration via `append_consumption` for both `Consumed` and
  `Replayed` outcomes, so a narration lost to a crash between the row CAS
  and the evidence append is healed by replaying the durable step.
  Returns `ConsumedArtifact{approval, outcome, artifact, narration}` —
  verified bytes and transition outcome together. Module documentation
  states SALSA-2-11/2-12 must consume only through this path.

### Rust: consistency crate (N3 — the shared verifier)
- `consistency::binding::check_digest_binding(records, approvals,
  cas_verified) -> Result<DigestBindingReport, String>`: pure, no DB —
  the same evaluator backs the CLI and the conformance tests. Three legs:
  gate (recompute the gated plan digest via the 2-05 N3 locating rule
  from the latest record; the latest malformed producer fails closed with
  `gate_producer_invalid` and never falls back to an earlier valid one),
  approval (set-based row↔evidence agreement on (gate, approver, digest);
  equal duplicates are `approval_evidence_multiplicity_ambiguous`), and
  consumption (verifying-CAS resolution for every consumed row + exactly
  one `consumptions[]` narration per `approval_id` agreeing on gate,
  digest, and consumer key; orphan or duplicate narrations are
  divergences). Malformed/undeclared-version records fail the whole check
  closed. Every issue carries `approval_id`, `expected_digest`,
  `actual_digest` (JSON `null` when unavailable, never omitted) and a
  human-readable detail (FR-9). Rows present but none consumed yields an
  informational note, not a failure (N3/FR-10).

### Rust: salsa-cli crate (N3 — operator surface)
- `salsa check consistency <request-id> [--json]` gains the
  `digest_binding` section: approval rows → plain binding data, a
  verifying CAS read per consumed digest (missing or corrupt → `false`;
  store access failure → hard error), stored record bytes → the shared
  evaluator. The binding is computed before any telemetry query, so the
  degraded (Jaeger/attribution unavailable) output also carries
  `digest_binding`. The clean flag, human issue list, issue count, and
  exit code all incorporate binding issues; informational notes print on
  the clean path.

## 2. Acceptance criteria

| AC | Status | Evidence |
| --- | --- | --- |
| 1. Digest assertion enforced atomically in the single-row CAS; N1 semantics unit-tested | DONE | `crates/approvals/src/lib.rs` (`AND approved_digest = $3`); `crates/approvals/tests/postgres.rs::consume_is_digest_asserting_and_a_mismatch_fails_closed` + updated idempotent-handler and revoked/race tests (6/6 green against disposable DBs) |
| 2. Consume-through-CAS helper is the documented sole consumption path, returns verified bytes + outcome, fails closed on absent/mismatched artifacts | DONE | `crates/orchestration/src/consumption.rs`; `crates/orchestration/tests/consumption.rs` (5/5 green): wrong/absent digest, corrupted artifact, revoked row, consume/replay/divergent-replay, narration-failure healing |
| 3. `salsa check consistency` three-way verification with stable `--json`, catching each manufactured divergence | DONE | `crates/consistency/src/binding.rs` + CLI wiring; 11 binding unit tests manufacture every divergence kind (gate mismatch, malformed producer fail-closed/no-fallback, row↔evidence mismatch both directions, multiplicity ambiguity, CAS missing/corrupt, narration missing/mismatch/duplicate/orphan, revoked-row gate skip, JSON null-field stability); CLI cas-map + conversion tests green |
| 4. Consumption appends its vocabulary-conformant evidence record; missing narration detected by the checker | DONE | schema + `validate_v2_contract` + `append_consumption` (22 evidence lib tests, DB test `consumption_narration_is_append_or_return_keyed_by_approval_id` incl. 4-way concurrency race with exactly one append); checker issue kind `consumption_evidence_missing` unit-tested |
| 5. DoD green; no locked file beyond the E2-18 grant; no model-name literal outside `config/`; zero new external dependencies | DONE | §3 below; locked-path audit shows exactly the two granted files; model-name grep clean on all touched files; `git diff fe17348 -- crates/Cargo.lock` shows only workspace-internal edges |

Plan Phase-5 walkthrough (ticket §6 validation) in executable form:
`crates/consistency/tests/three_way_binding.rs::walkthrough_approve_reject_wrong_digest_consume_replay_stays_green`
(ignored, disposable DB) — approve (CAS put + planning/grant evidence +
reserve) → binding green with the unconsumed-rows informational note →
consume with the WRONG digest rejected (`DigestMismatch` naming both
digests, row still `reserved`, nothing narrated, binding still green) →
consume with the right digest (`Consumed`, verified bytes returned,
narration appended) → replay (`Replayed`, no second narration, same
narration seq) → final binding report clean with 1 approval checked and
`verify_chain` clean over exactly 2 records. Run green 2026-11-22.

## 3. Definition-of-done outputs (all from `crates/`)

| Check | Result |
| --- | --- |
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | 0 failures (53 suites; one unrelated pre-existing flake in `stage-runner::gitops` appeared once under full parallel load and passes in isolation and on re-run) |
| `cd ../contracts/tests && npm test` | all suites green (v0/v1 invariants, v2 suite 48 passed incl. C1–C10, lockedfiles mirror, fixture-port) |
| `git diff fe17348 -- crates/Cargo.lock` | only workspace-internal dependency edges (`approvals` → consistency/orchestration, `serde_json` → evidence); zero new external packages |
| Ignored DB tests (disposable `SALSA_TEST_*` databases) | approvals 6/6, evidence consumption + disposition green, orchestration consumption 5/5 + planning_workflow 8/8, consistency walkthrough green, salsa-cli ignored suite green for every test runnable on disposable databases (see §5) |
| Locked-path audit | changed locked files = exactly `contracts/schemas/evidence-envelope.v2.schema.json` and `contracts/tests/schema-invariants-v2.test.mjs` (the E2-18 grant) |
| Model-name literals outside `config/` | none in any touched file |

## 4. Judgment calls

1. **Binding evaluator lives in `crates/consistency`, not `salsa-cli`.**
   The plan names the CLI as the changed surface; a pure
   `consistency::binding` module lets the CLI and the walkthrough test
   share one verifier instead of duplicating the three legs. The CLI
   remains the only operator surface.
2. **Narration envelope shape.** `append_consumption` writes a minimal v2
   envelope: empty `stages`, no `approvals`, outcome `pending`, with
   `request_type`/`provenance`/`policy`/`economics` carried forward from
   the request's latest record. `pending` avoids fabricating an
   acceptance basis for a record that narrates consumption, not a
   verdict. Consequence: a consumption narration as the latest record
   means digest-locating walks use the latest *producer-bearing* record —
   the binding evaluator does exactly that by scanning the full history.
3. **Revoked rows are skipped by the gate leg.** N3 says "for each
   approval row", but after a replan a revoked approval legitimately
   binds a superseded digest; comparing it to the current gated digest
   would be a standing false positive. Revocation is terminal (2-05);
   revoked rows remain fully checked by the approval leg.
4. **Replay also narrates.** `consume_verified` calls
   `append_consumption` on `Replayed` outcomes too: append-or-return
   makes this idempotent, and it heals a narration lost between the row
   CAS and the evidence append (tested:
   `narration_failure_after_cas_is_healed_by_replaying_the_durable_step`).
5. **Uniqueness mechanism.** Event-scoped serialization = the existing
   global `chain_head FOR UPDATE` lock every append already takes (plus a
   per-approval advisory lock), satisfying E2-18 rule 4 without schema
   changes; a 4-way concurrent race test proves exactly one append.
6. **G1 parity edit.** The v1↔v2 structural-parity check in the v2 suite
   masks `properties.consumptions` (alongside the existing disposition
   mask) — required for the suite to stay truthful about "additive only",
   and within the `contracts/tests/` grant.
7. **N6 vs E2-18.** N6's "contracts/schemas/*, contracts/tests/*
   untouched" is superseded for exactly the two granted files by the
   amended N4/E2-18 T3 authorization; no other locked path changed.
8. **CLI CAS semantics.** In `consumed_digest_cas_map` a
   `DigestMismatch` (corrupt stored bytes) maps to `false`
   (`cas_artifact_missing` finding) while database errors remain hard
   errors, mirroring `disposition_cas_issues`.

## 5. Pre-existing issues observed (not caused by, and not fixed under, this ticket)

- **SALSA-2-14 escalation-disposition ignored tests fail on disposable
  databases**: `artifact-store/migrations/0001_artifact_store.sql`
  constrains `provenance IN ('factory', 'imported-post-hoc')`, but 2-14's
  `Provenance::OperatorAuthored` writes `'operator-authored'` —
  `tests::escalation_disposition_accept_path_end_to_end` and
  `tests::escalation_disposition_reject_and_preexisting_artifact_fail_closed`
  fail with `artifacts_provenance_check`. The failing path
  (artifact-store, migrations, disposition flow) is byte-identical to
  base commit `fe17348`; a registered ADR-0009 migration is 2-14
  follow-up territory, out of this ticket's scope and grant.
- **Factory-stack-only ignored tests** (`evidence/tests/{postgres,
  postgres_v1,grants}.rs`, `consistency/tests/consistency.rs`) require
  `FACTORY_*_DATABASE_URL` and by design reset tables on the live factory
  database; deliberately not run (this ticket's rules forbid targeting
  the factory database). All of this ticket's tests use disposable
  databases.
- **`orchestration/tests/live_restate.rs`** (SF-1-17 live harness:
  downloads Restate, own docker Postgres) fails in this environment
  because the downloaded server binds ingress to a unix socket, so the
  script's TCP health check never passes — environmental, unrelated to
  this diff (the disposable-DB planning-workflow suite, 8/8, covers the
  orchestration code paths).

## 6. Premise drift

None. The code matched the plan's verified facts everywhere this ticket
touched: `Approvals::consume` had no callers outside the approvals
crate's own tests, the CAS `get` is a verifying read, the 2-05 N3
digest-locating rule matches the CLI's implementation, and the v2 schema
(SALSA-2-14) existed on the base commit as E2-18 presumes.
