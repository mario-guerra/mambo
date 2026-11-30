# SALSA-3-03 — Kill switch: `salsa kill`

**Sprint:** 3 / W0 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (58bee7c)
(amended 2026-11-29 after phase-0 discovery — see
`docs/reports/phase-3/SALSA-3-03-discovery.md`)

**Depends on:** nothing (parallel-safe with 01/04/05/07). Touches
`crates/salsa-cli`, `crates/orchestration`, `crates/sandbox`, and
`crates/evidence` (new record type only if the envelope permits it —
see the frozen-schema rule below).

**Spec basis:** audit row 1.6; remediation plan row 1.6; Phase-3 SCOPE
W0-3; ADR-0001 (durable orchestration via Restate); ADR-0007
(evidence).

## 1. Why

A runaway or misbehaving run can currently only be stopped by killing
containers by hand and letting Restate retry into the void. Verified
fact: the `salsa` CLI (`crates/salsa-cli/src/main.rs`) exposes
version, verify-chain, evidence, approve, check, escalation, migrate,
artifact, publish, gh, and plan — there is no kill/cancel verb
anywhere in the workspace. The factory's safety story requires that
the operator can stop any request, immediately, with the stop itself
on the evidence chain.

## 2. Verified facts (build against these)

- **Correction (discovery, 2026-11-29):** the original claim that
  `IntakeRecord.invocation_id` is "persisted at admission" was wrong.
  Intake state is an in-memory `Mutex<HashMap>`
  (`crates/intake/src/lib.rs:62-80`) and does not survive restart.
  Do NOT build invocation discovery on intake state. Instead:
  Restate itself is the durable invocation store — the admin API at
  `127.0.0.1:9070` exposes `POST /query` executing SQL over
  `sys_invocation` (columns: `id`, `target`, `status`,
  `last_failure`; send `accept: application/json`). Invocation
  targets encode the request key, giving request-id correlation with
  no local persistence. (The intake durability gap itself is logged
  as a ledger item, out of this ticket's scope.)
- The Restate admin API is bound host-side at `127.0.0.1:9070`
  (`infra/compose/docker-compose.yml`), pinned `restatedev/restate:1.8.1`.
  Cancellation surfaces verified by discovery:
  `PATCH /invocations/{id}/cancel`, `PATCH /invocations/{id}/kill`,
  `DELETE /invocations/{id}?mode=Cancel|Kill|Purge`; 409 = already
  terminal.
- Sandbox lifecycle is owned by `crates/sandbox`
  (`src/lifecycle.rs`); stage containers are labeled/launched through
  it. Investigate what handle (container name/id) exists durably to
  terminate a live sandbox for a given request.
- The evidence envelope schemas are **frozen**. The existing record
  type that fits a kill (verified against
  `contracts/schemas/evidence-envelope.v2.schema.json`, already routed
  by `validate_declared_envelope`): a terminal v2 envelope with
  `outcome.status: "abandoned"`, `stages: []` legal (no `minItems`),
  one `compensations[]` entry per fenced invocation
  (`mutation_ref: "restate-invocation:<id>"`,
  `action: "cancel-invocation"`) and per terminated container
  (`mutation_ref: "container:<id>"`, `action: "stop-container"`),
  `result` ∈ {compensated, failed, manual-intervention-required}, and
  an `approvals[]` entry carrying the operator principal
  (`gate: "operator-kill"`, `approved_digest` = digest of the request
  envelope acted on). Remaining required fields (`request_type`,
  `provenance`, `policy`, `economics`) are reconstructible from the
  durable request envelope in CAS. No schema change is needed or
  permitted.
- Stage containers are Docker-labeled with request/stage identity by
  `crates/sandbox/src/lifecycle.rs:580-706`; enumerate live
  containers for a request via `docker ps --filter label=…`. No
  durable "lifecycle fence" is required — best-effort stop with
  faithful recording of failures (via `compensations[].result`) is
  the bar.

## 3. Required change

1. **`salsa kill <request-id>`**: (a) cancels/kills the Restate
   invocation(s) recorded for that request via the admin API,
   fail-closed with a clear error when the invocation id is unknown;
   (b) terminates any live sandbox container(s) belonging to the
   request; (c) appends an evidence record for the kill carrying the
   operator principal, the request id, what was fenced (invocation
   ids), and what was terminated (container ids), chained like every
   other record.
2. **`salsa kill --all`**: the same, across every request with a
   non-terminal status; refuses to run without an explicit
   `--yes` confirmation flag.
3. Idempotency: killing an already-terminal request is a no-op that
   says so and appends nothing.
4. A killed request must not be resumable into side effects: document
   (in the exit note) what Restate guarantees for a cancelled
   invocation on the pinned version, and verify by test or live probe
   that no stage completes after the kill.

## 4. Acceptance criteria

1. [x] Unit/integration tests: unknown request id refuses; terminal
   request no-ops; the evidence record is appended with the correct
   fields and chains verifiably.
2. [x] A live kill evidence record: start a disposable request, kill it
   mid-flight, paste `salsa evidence <id>` output showing the kill
   record, and `salsa verify-chain` green, into the exit note.
3. [x] `--all` requires `--yes`, refuses otherwise.
4. [x] Remediation plan row 1.6 flipped to
   `REMEDIATED (pending re-audit)` with the live-kill evidence
   reference, in the same commit.
5. [x] DoD green from `crates/`.

## 5. Out of scope

Pause/resume semantics; partial-stage rollback; kill via the future
dashboard (W3 consumes this verb later); any schema change; spend
reconciliation beyond what the gateway already records.

## 6. Permitted new dependencies

None expected; the workspace already ships an HTTP client and the
Docker CLI is already how `crates/sandbox` manages containers. Any
new crate = escalate.
