# SALSA-3-03 phase-0 discovery

**Disposition: Discovery complete; implementation viable; recommend ticket
amendment then implementation dispatch.**  This is discovery only.  No runtime,
schema, migration, configuration, or infrastructure behavior was changed.

## Scope and evidence

- Inspected immutable repository ref: `f548a3d2e589715c02ca0426d6c9ff8b3f21c94e`.
- Ticket and planning inputs: `docs/tickets/phase-3/SALSA-3-03-kill-switch.md`,
  `docs/tickets/phase-3/README.md`, `.lockedfiles`, and `.tmp/gated-plan.md`.
- Source paths inspected: `crates/intake/src/lib.rs`,
  `crates/orchestration/migrations/0001_execution_state.sql`,
  `crates/orchestration/src/execution/{engine.rs,persistence.rs,wiring.rs}`,
  `crates/sandbox/src/lifecycle.rs`, `crates/stage-runner/src/execution.rs`,
  `crates/evidence/{migrations/0001_evidence_store.sql,src/lib.rs}`,
  `crates/contracts/src/lib.rs`,
  `contracts/schemas/evidence-envelope.{v0,v2}.schema.json`,
  `crates/salsa-cli/src/main.rs`, and `infra/compose/docker-compose.yml`.

## Request and operation persistence

### Actual request persistence

There is no durable request repository or request-status table.  `IntakeInner`
contains `requests: Mutex<HashMap<String, StoredRequest>>`
(`crates/intake/src/lib.rs:62-80`).  `StoredRequest` holds the request envelope,
`Pending` status, target refs, policy decisions, Restate `invocation_id`, and
optional evidence reference.  It is process memory, so it disappears on intake
restart.

Admission checks the mutex for a duplicate, sends to Restate, and only then
inserts the `StoredRequest` (`crates/intake/src/lib.rs:286-329`).  The Restate
send is `POST /PlanWorkflow/{request_id}/plan/send`; it treats success or 409
as accepted and reads `invocationId` or `x-restate-id`
(`crates/intake/src/lib.rs:339-405`).  `IntakeState::get` is only a mutex read
of that map (`crates/intake/src/lib.rs:422-437`).  There is no persisted
terminal status, lease, version, kill state, reconciliation record, clear, or
reset API.

### Ticket discrepancy and implementation note

The ticket's verified fact that intake persists `IntakeRecord.invocation_id` is
incorrect for this ref: the cited value is held only in the in-memory map
above.  This is a valuable pre-existing intake durability gap and should be
corrected in the ticket.

It is not a kill-switch STOP condition.  Restate is the durable invocation
store, and the request envelope is available from CAS.  The kill path can
discover invocation IDs from Restate directly and reconstruct the required
terminal evidence from that durable envelope; it need not first commit a new
local kill-intent row.  A durable intake ledger row remains a recommended,
separate improvement outside this ticket.

### Durable execution operations

The separate execution lane has `execution_operations` and `execution_claims`
only (`crates/orchestration/migrations/0001_execution_state.sql:13-38`).  An
operation key is `(request_id, stage_name, attempt)`, with only `dispatched` or
`completed` states.  `ExecutionStateRepo::insert_dispatched` commits a
pre-dispatch row; replay returns `AlreadyCompleted` or `InDoubt`
(`crates/orchestration/src/execution/persistence.rs:207-253`).
`complete_operation` makes the one-way state transition and all claims in one
SQL transaction, with idempotent matching replay and fail-closed mismatch
behavior (`persistence.rs:258-349, 435-487`).  `completed_operation` and
`completed_operation_for_output_digest` are reads of completed operation rows
(`persistence.rs:351-429`).

`run_execution` calls `insert_dispatched` before it invokes the stage driver
(`crates/orchestration/src/execution/engine.rs:185-290`).  Its `StatePort` has
no kill, fence, request-terminal, lock/lease, or reconciliation method
(`engine.rs:95-145`).  The existing durable rows protect a stage operation;
they are not authoritative request lifecycle state and cannot record or gate a
kill.

**Migration conclusion:** the existing operation tables are not a request
ledger and have no kill state, but the viable implementation uses Restate for
invocation discovery and CAS for envelope reconstruction.  No migration is
required for the ticket's best-effort kill and evidence path.  A durable intake
ledger remains a separately recommended follow-up, not a prerequisite.

## Pinned Restate contract

`infra/compose/docker-compose.yml:35-45` pins
`restatedev/restate:1.8.1` and binds its admin port to `127.0.0.1:9070`.
Read-only `GET http://127.0.0.1:9070/openapi` reported OpenAPI version `1.8.1`.
No mutation request was sent.

The installed OpenAPI defines these forms:

| Purpose | Endpoint | Request | Responses / consequence |
|---|---|---|---|
| Graceful cancellation | `PATCH /invocations/{invocation_id}/cancel` | path ID; no body | `200` or asynchronous `202`; also `400`, `404`, `409`, `503` |
| Hard stop | `PATCH /invocations/{invocation_id}/kill` | path ID; no body | `200`; also `400`, `404`, `409`, `503` |
| Legacy/general operation | `DELETE /invocations/{invocation_id}?mode=Cancel\|Kill\|Purge` | path ID and mode | `202` |

The published admin surface also exposes `POST /query`, which executes SQL
against Restate system tables.  A read-only request of the form
`{"query":"SELECT id, target, status FROM sys_invocation"}` returns
`sys_invocation` rows; the available columns include `id`, `target`, `status`,
and `last_failure`.  Invocation targets encode the request key, providing
request-ID correlation without intake memory.  `409` denotes an invocation
already completed and cannot be cancelled/killed; `202` for `cancel` means
only that processing is asynchronous, not that cancellation completed.

There is no cancellation idempotency key, but `POST /query` supplies the
recovery mechanism missing from the initial assessment: after a crash between
cancel submission and evidence persistence, query the correlated invocation
row(s), inspect their status/last failure, then record the observed completed
or failed best-effort outcome.  This is a source- and installed-API-grounded
reconciliation path, not a claim that a `202` itself proves cancellation or
prevents all later side effects.

## Frozen evidence envelope and chain

The applicable existing frozen record type is
`contracts::EvidenceEnvelopeV2` (`crates/contracts/src/lib.rs:803-828`).
`validate_declared_envelope` already routes declared v2 bytes to
`validate_v2_contract` (`crates/evidence/src/lib.rs:602-640`).  The v2 schema
requires the envelope fields but has no `minItems` on `stages`, so an empty
array is legal when a request is killed before stage completion
(`contracts/schemas/evidence-envelope.v2.schema.json:8, 114-243`).

The schema-valid kill mapping is:

| Required kill fact | v2 surface and mapping |
|---|---|
| Request ID | `request_id`. |
| Operator principal and timestamp | One `approvals[]` entry: `gate: "operator-kill"`, `approver: <principal>`, `approved_digest: <digest of acted-on request envelope>`, `granted_at: <timestamp>` (`evidence-envelope.v2.schema.json:334-348`). |
| Fenced invocation IDs | One `compensations[]` entry per invocation with `mutation_ref: "restate-invocation:<id>"`, `action: "cancel-invocation"`, and the observation timestamp in `at`. |
| Kill operation ID | The appended evidence record's chain `seq` and `record_hash`, returned by `EvidenceStore::append`, identify the operation. |
| Discovered/terminated/remaining container IDs | One `compensations[]` entry per resource with `mutation_ref: "container:<id>"`, `action: "stop-container"`, and `at`; remaining resources receive their observed failed/manual-intervention result. |
| Completed disposition | Terminal `outcome.status: "abandoned"` (`evidence-envelope.v2.schema.json:384-410`). |
| Partial/unresolved disposition | Per-resource `compensations[].result`: `compensated`, `failed`, or `manual-intervention-required`, with optional `detail` carrying the observed failure/reconciliation detail (`evidence-envelope.v2.schema.json:245-260`). |
| Remaining required envelope fields | `request_type`, `provenance`, `policy`, and `economics` reconstructed from the durable request envelope in CAS. |

Each compensation must also provide a schema-valid UUIDv7 `stage_id`; use the
request's applicable stage ID for its associated resource.  The required
fields are `stage_id`, `mutation_ref`, `action`, `result`, and `at`; the
identifier and action fields are free strings and the result enum faithfully
represents successful, failed, and manual-intervention-required termination.
Thus no schema modification or ad hoc field is needed.

The current store validates declared v0/v1/v2 bytes before every append
(`crates/evidence/src/lib.rs:602-640`).  `EvidenceStore::append` validates then
holds the global `chain_head` row lock while inserting the record and advancing
the cursor in one transaction (`evidence/src/lib.rs:150-160, 1308-1374`).
`append_idempotent` is specifically one terminal envelope per request and
rejects different bytes on retry (`evidence/src/lib.rs:164-204`), so it cannot
provide append-or-return semantics for a separately retried kill event.
`verify_chain` reads and checks every sequence/hash/cursor in a repeatable
read transaction (`evidence/src/lib.rs:459-588`).

**Finding:** the existing frozen v2 contract faithfully encodes the terminal
kill record and per-resource partial/unresolved outcomes.  No schema change is
required.

## Lifecycle, workflow, and container ownership

`sandbox::launch`/`launch_until` receive only caller-provided request and stage
IDs and return a process-local `SandboxHandle` containing generated resource
names and cleanup state (`crates/sandbox/src/lifecycle.rs:111-145, 161-280`).
`start_stage_resources` labels the network, proxy, and sandbox with the stage
identity, then creates them with Docker (`lifecycle.rs:580-706`).  The stage
runner constructs `PlaneAStageSandbox` with the execution request ID and
stage ID and calls `sandbox::launch_until` (`crates/stage-runner/src/execution.rs:1190-1310`).

The supported cleanup API is handle-based: `destroy(&SandboxHandle)` and
`quiesce(&SandboxHandle)` remove known resources (`crates/sandbox/src/lifecycle.rs:191-224,
982-1018`).  There is no public request-label enumeration or request-level
stop/kill API, but the existing `salsa.request_id` labels make ordinary Docker
enumeration implementable in ticket scope (for example, `docker ps --filter
label=salsa.request_id=<request-id>`).  The implementation must use that
enumeration, attempt best-effort stop for every returned resource, and record
each result using the v2 compensation mapping above.

There is no durable lifecycle fence.  `ExecutionStateRepo` persists
pre-dispatch state, then `RunnerStageDriver::run_stage` provisions/launches a
sandbox without consulting kill state (`crates/orchestration/src/execution/engine.rs:185-290`,
`crates/orchestration/src/execution/wiring.rs:405-505`).  This is not a ticket
STOP condition: the ticket requires best-effort container stop with faithful
recording of failures, not a new durable admission/resumption fence.

## Locked files and dependency boundary

`.lockedfiles` forbids all `contracts/schemas/*`, architecture ADRs, policy,
ticket, workflow, and listed infrastructure paths.  The report path is not
locked.  The viable implementation uses the existing frozen v2 contract, so
it does not need to modify any locked schema.  The ticket permits no new
dependencies, and none is required by the discovered implementation boundary.

The existing CLI framework is `Command` in `crates/salsa-cli/src/main.rs:69-152`
and dispatch at `main.rs:274-335`; it has no kill verb.

## Recommendation for ticket amendment and dispatch

**Discovery complete; implementation viable; recommend ticket amendment then
implementation dispatch.**  Amend the ticket's incorrect claim that intake
persists the invocation ID, and describe Restate query as the invocation
source of truth.  The implementation plan is:

1. Add the CLI `kill <request-id>` and guarded `kill --all --yes` commands in
   `crates/salsa-cli/src/main.rs`, following the existing command/error paths.
2. Use the Restate `POST /query` surface to find `sys_invocation` rows by
   request-key target, submit the dedicated cancel/kill endpoint for each ID,
   and re-query status/last failure after any crash/retry window.
3. Add request-label Docker enumeration and best-effort stop helpers in
   `crates/sandbox/src/lifecycle.rs`; retain every result, including failures.
4. Reconstruct the v2 terminal envelope from the CAS request envelope; append
   operator approval and per-invocation/container compensation records, with
   `outcome.status: "abandoned"`, through `EvidenceStore::append`.
5. Cover unknown request, terminal no-op, `--all` confirmation, query/cancel
   recovery, label enumeration/stop failures, v2 envelope validation, and
   chain verification.  The existing evidence append transaction and verifier
   already provide the chain boundary.

The absence of a durable intake ledger and lifecycle fence remains a documented
follow-up risk, not a blocker to this ticket's specified best-effort behavior.

## Validation

From `crates/`:

```bash
cargo fmt --check
cargo test --workspace
```

Both commands passed.  No tracked path other than this report was changed.
