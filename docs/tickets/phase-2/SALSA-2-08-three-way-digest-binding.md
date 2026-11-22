# SALSA-2-08: Three-way digest binding (gate = approval = consumption)

**Sprint:** 2 · **Priority:** P0 · **Effort:** S–M · **Status:** PLANNED — plan converged (req 01a2056f, seq 45); E2-18 resolved; build blocked on SALSA-2-14 merge (v2 schema must exist)
**Dispatch mode:** factory planning run (not direct).

## 1. Overview

Defect 8 (ratified Phase 2 scope): nothing proves that the plan digest
selected for execution is the exact artifact the critique and happy
gates evaluated and the approval reserved. After SALSA-2-05 the chain is
two-thirds bound: the grant locates the gated plan digest and reserves a
row carrying `approved_digest` (gate = approval). The last leg is open:
`consume(approval_id, consumer_key)` records *who* consumed the approval
but never *which bytes* they went on to act on — a consumer could
reserve against digest A and execute digest B, and no record would
disagree.

This ticket closes the triangle:

1. consumption is digest-asserting — the consumer must present the
   digest it is about to act on, and consumption fails closed unless it
   equals the reserved `approved_digest` and resolves in the CAS;
2. the operator can verify the whole triangle after the fact for any
   request, and the consistency checker reports any divergence.

Consumers arrive in SALSA-2-11/2-12; this ticket delivers the binding
mechanism and the verification, with tests standing in for the future
consumers.

## 2. Technical

### Verified facts (sources read 2026-11-20)

- SALSA-2-05 (normative, merge-pending): `approvals` table row
  `{approval_id, request_id, gate, approved_digest (sha256-checked),
  approver, state reserved→consumed|revoked, consumer_key,
  state_changed_by, …}`; transitions are single-row CAS;
  `consume(approval_id, consumer_key) -> Consumed | AlreadyRevoked` is
  the defect-2 idempotent handler keyed
  `<request_id>/<stage>/<attempt>`; `crates/approvals` exposes the only
  write path. `consume` has **no production callers** until 2-11/2-12 —
  its signature is still movable without migration.
- 2-05 N3's digest-locating rule: the gated plan digest is the single
  `artifacts` entry of the last plan-producing stage
  (`architect`/`revise`) in the latest envelope; the happy-gate record
  carries the gate verdict output, not the plan.
- v1 envelopes (merged, SALSA-2-01) carry top-level `approvals[]`
  entries with `approved_digest`; the evidence chain is the narration,
  the row is authoritative for consumption.
- CAS (`crates/artifact-store`, merged): `get(digest)` verifies bytes
  hash to the requested digest before returning (a successful get IS
  proof of content-digest correspondence); `exists(digest)` checks
  presence. Planning artifacts are persisted to CAS (SALSA-2-04).
- `salsa check consistency <request-id>` is the cross-store checker;
  2-05 N6 extends it to approval-row/evidence agreement.

### Normative requirements

**N1 — Digest-asserting consumption.** The `approvals` consume API gains
a required digest assertion: the caller passes the digest of the
artifact it is about to consume. The CAS-row transition succeeds only if
the asserted digest equals the row's `approved_digest` (enforced in the
same atomic UPDATE's WHERE clause or an equivalent single-row CAS — no
read-then-write window). Mismatch fails closed, identifying both
digests, and leaves the row `reserved`. Idempotent-replay semantics
(same `consumer_key`, same digest, already consumed → success) are
preserved; a replay with a *different* digest fails closed.

**N2 — Consume-through-CAS helper.** The approvals crate (or its caller
surface — plan's choice) provides the one blessed consumption path for
future consumers: given `approval_id`, `consumer_key`, and the expected
digest, it (a) resolves the digest from the CAS via the verifying
`get` — absence or digest mismatch fails closed before any state
transition; (b) performs the N1 consume; (c) returns the verified bytes
and the transition outcome together, so a consumer cannot obtain
approved content without consuming or consume without obtaining the
exact approved content. Documentation on the API states that 2-11/2-12
must consume only through this path.

**N3 — Three-way verification.** `salsa check consistency <request-id>`
gains the binding section. For each approval row of the request:
- **gate leg:** recompute the gated plan digest from the evidence chain
  via the 2-05 N3 locating rule and compare to `approved_digest`;
- **approval leg:** the v1 envelope `approvals[]` entry agrees with the
  row (digest, gate, approver) — extending 2-05 N6;
- **consumption leg:** if `state='consumed'`, the `approved_digest`
  resolves in the CAS (verifying read) and the consumption evidence
  record (once 2-11/2-12 write one — absence is reported as
  informational, not failure, until a consumer exists) agrees.
Any divergence is a reported failure with both sides printed. Stable
`--json` output extends the existing consistency format.

**N4 — Evidence narration (AMENDED per E2-18 ruling).** The consume
transition appends an evidence record (same evidence-as-commit ordering
as 2-05 N5: row CAS commits first, then evidence) as a typed
`consumptions[]` entry under the T3-authorized `evidence-envelope.v2`
amendment (see `docs/reports/phase-2/escalations.md` E2-18): entry =
`{approval_id, gate, approved_digest, consumer_key, consumed_at}`.
Exactly one semantic narration per `approval_id` (append-or-return;
conflicting identity reuse is an integrity failure; durable uniqueness
or event-scoped serialization required — `append_idempotent` must not be
reused). The consistency check detects a consumed row lacking its
narration and verifies gate/digest/consumer-key equality by
`approval_id`.

**N5 — Tests stand in for consumers.** Unit/integration tests cover:
mismatch rejection (asserted ≠ reserved), replay-same-digest success,
replay-different-digest rejection, consume-through-CAS failing closed on
absent artifact, revoked-row rejection, and the three-way check
catching each manufactured divergence (gate≠approval, approval≠row,
consumed-but-absent-from-CAS). Live-Postgres tests follow the
disposable-database convention; never mutate the live `factory`
database.

**N6 — No schema or policy changes.** `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*` untouched. If the binding proves
unrepresentable with existing envelope vocabulary, escalate — do not
bend the envelope. The `approvals` table may gain columns only via a
new registered ADR-0009 migration; existing rows must remain valid.

### Out of scope

- Actual execution-side consumers (SALSA-2-11) and operator dispatch
  (2-12); PR-side binding (2-13).
- Revocation semantics changes (2-05 owns them).
- Any manifest *service*; the evidence chain + approvals table + CAS
  **are** the manifest in Phase 2 (the enterprise-service shape is
  already a gap-ledger concern, entry 10's family — add a row only if
  the plan finds this framing missing from the ledger).

## 3. Acceptance criteria

1. Consume requires a digest assertion enforced atomically in the
   single-row CAS; all N1 semantics unit-tested.
2. The consume-through-CAS helper is the documented sole consumption
   path, returns verified bytes + outcome atomically from the caller's
   perspective, and fails closed on absent/mismatched artifacts
   (tested).
3. `salsa check consistency` performs the three-way verification with
   stable `--json`, catching each manufactured divergence (tested).
4. Consumption appends its evidence record (vocabulary-conformant);
   missing narration is detected by the checker (tested).
5. DoD green from `crates/` (`fmt`, `clippy -D warnings`,
   `test --workspace`); `npm test` in `contracts/tests` unchanged and
   green; no locked file touched; no model-name literal outside
   `config/`; zero new external dependencies.

## 4. Dependencies

SALSA-2-05 (approvals crate/table — this ticket changes its consume
surface before any production caller exists). SALSA-2-03/2-04 merged
(CAS + planning artifacts in CAS). Dispatch only after 2-05 merges.

## 5. Permitted new dependencies

None.

## 6. Validation

Planning run: `plan-ticket.sh run docs/tickets/phase-2/SALSA-2-08-three-way-digest-binding.md`
(default $5 budget). Builder DoD per acceptance criterion 5; exit
report to `docs/reports/phase-2/` with a live walkthrough: approve →
consume-with-wrong-digest (rejected) → consume-with-right-digest →
three-way check green.
