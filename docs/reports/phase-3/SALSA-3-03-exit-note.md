# SALSA-3-03 exit note — kill switch: `salsa kill`

## SALSA-3-03-01 pre-flight verification and Restate probe

All pre-flight gates cleared on the live pinned stack (2026-11-29,
`restatedev/restate:1.8.1`, admin API self-reporting `{"version":"1.8.1"}`
at `GET http://127.0.0.1:9070/version`). Findings, with sources:

### Invocation discovery and correlation (durable, no intake state)

- `POST http://127.0.0.1:9070/query` with BOTH `content-type:
  application/json` and `accept: application/json` executes SQL over
  `sys_invocation`. Useful columns verified live: `id`, `target`,
  `target_service_name`, `target_handler_name`, `target_service_key`,
  `status`, `completion_result`, `completion_failure`, `invoked_by`,
  `invoked_by_id`, `invoked_by_target`, `created_at`.
- Root workflow invocations carry the request id directly:
  `target_service_key` equals the request UUID for both `PlanWorkflow`
  (handler `plan`; producer: `crates/intake/src/lib.rs:339-405` posts
  `/PlanWorkflow/{request_id}/plan/send`; workflow:
  `crates/orchestration/src/lib.rs:144-149`) and `ExecutionWorkflow`
  (key must equal the execution request id,
  `crates/orchestration/src/lib.rs:114-127`). Observed live target form:
  `PlanWorkflow/<uuid>/plan`.
- Child invocations (`PlanningStageService/execute`,
  `EvidenceAppendService/append`) have no service key; they correlate via
  `invoked_by_id` and are terminated by cancellation propagation from the
  root (observed live, below). The kill verb fences root invocations
  selected by `target_service_key = <request uuid>`; the uuid is
  validated as UUIDv7 before being interpolated into the query, so the
  statement is parameter-safe.
- Observed status value on this stack: `completed` (terminal). The
  implementation classifies `completed` as the sole terminal status and
  treats every other value (`pending`, `ready`, `running`, `suspended`,
  `backing-off`, `scheduled`, …) as non-terminal/fence-eligible, which is
  fail-safe: cancelling a non-running invocation is still acknowledged.

### Selected Restate operation and observed cancellation guarantee

Probe: a disposable live planning run (request
`01a22927-ee3d-722e-a457-3046d2022846`, invocation
`inv_15S2nLBSG8iU6qDW4riJFFOs7iC6d2TMw6`), killed mid-flight while its
child stage invocation was `running`.

- **Selected operation: `PATCH /invocations/{id}/cancel`** (graceful
  cancellation). Live observations on 1.8.1:
  - Cancel of the running root returned **HTTP 202** (acknowledgement is
    asynchronous — a 202 does not itself prove termination).
  - ~3 s later the root was `status=completed`,
    `completion_result=failure`, `completion_failure="[409] cancelled"`.
  - Cancellation **propagated to the child** `PlanningStageService/execute`
    invocation: within ~30 s it was also `completed` /
    `"[409] cancelled"` without the stage completing.
  - Re-cancel of the terminal invocation returned **HTTP 409**
    (`"was already completed"`) — the idempotent terminal race.
- **Observed cancellation boundary:** the one in-flight journaled side
  effect (a model call already running inside the child's `ctx.run`)
  drained to completion and recorded exactly one attribution row 28 s
  after the cancel acknowledgement; after the child terminated, **no
  further attribution rows, no stage completion, no terminal evidence
  envelope, and no containers** appeared for the request over a 60 s+
  observation window. The workflow's own evidence append never ran
  (0 evidence records). This matches ticket requirement 4: no stage
  completes after the kill; the only post-acknowledgement activity is
  the drain of the side effect that was already executing.
- `PATCH /invocations/{id}/kill` and `DELETE /invocations/{id}?mode=…`
  exist on the installed OpenAPI surface but were not selected: `cancel`
  is the graceful surface, it demonstrably propagates to children, and
  the plan's guardrails require exactly one probe-verified operation with
  no unverified fallback.

### Durable request-context reconstruction (CAS)

- The request envelope is persisted content-addressed during the
  `intake-classify` stage (`crates/orchestration/src/workflow.rs:663-667`,
  `put_json` = compact `serde_json::to_vec`, media type
  `application/json`, artifact key `request-envelope.v0`).
- Lookup by request id uses a parameterized needle search over the CAS
  (`SELECT digest, content FROM artifacts WHERE media_type =
  'application/json' AND position($1 in content) > 0` with needle
  `"id":"<uuid>"`), then a strict typed decode
  (`contracts::RequestEnvelope`, `deny_unknown_fields`) and equality
  checks on `schema_version`/`id`. Verified live: exactly one row for a
  completed request. Multiple distinct matching envelopes fail closed as
  ambiguity. A request admitted but killed before `intake-classify`
  persists the envelope is reported as an unknown durable request
  (refusal before any mutation) — fail-closed, recorded here as the only
  window in which the verb refuses a live run.
- Economics are reconstructed durably: `model_cost_usd` =
  `sum(cost_usd)` over `model_gateway_attribution` for the request (the
  same table `salsa plan --watch` polls), `budget_utilization` = spend ÷
  `budgets.cost_usd` from the envelope.

### Sandbox container identity and bounded Docker seam

- Producer labels (`crates/sandbox/src/names.rs:34-41`, applied at
  `crates/sandbox/src/lifecycle.rs:580-706`): `salsa.request_id=<id>`,
  `salsa.stage_id=<uuid>`, `salsa.stage_name=<name>`,
  `salsa.plane=linux-container`; pinned by the sandbox crate's own tests
  (`lifecycle.rs:1322-1324`, `names.rs:152-163`).
- Consumer: `docker ps --filter label=salsa.request_id=<id>` enumerates
  live request containers; `docker stop <id>` terminates them. Both run
  through a new bounded subprocess runner in `salsa-cli` (spawn → polled
  `try_wait` → `kill()` + `wait()` reap on deadline), mirroring the
  sandbox crate's deadline-supervision semantics.
- **Boundary decision:** the sandbox crate's `CommandRunner` seam is
  crate-internal, and adding a `sandbox` (or promoting any) dependency
  edge to `salsa-cli` would rewrite the `salsa-cli` package entry in
  `crates/Cargo.lock`, which this ticket freezes. The label key is
  therefore consumed as a documented literal in `salsa-cli`, test-pinned
  on both the producer side (sandbox tests above) and the consumer side
  (new `salsa-cli` unit test). No second label convention is created; no
  durable lifecycle table is added.

### Frozen evidence contract mapping (no schema change)

- Record type: existing `contracts::EvidenceEnvelopeV2`
  (`crates/contracts/src/lib.rs:803-828`), already routed by
  `validate_declared_envelope` → `validate_v2_contract`
  (`crates/evidence/src/lib.rs:602-640, 902-…`). `stages: []` is legal
  (no `minItems`); `outcome.status: "abandoned"` carries no conditional
  requirements; compensation `stage_id` must be UUIDv7; approval
  `approver` must be a canonical principal and `approved_digest` a
  `sha256:` digest — all verified against the coded validator.
- Mapping: one `compensations[]` entry per fenced invocation
  (`restate-invocation:<id>` / `cancel-invocation`) and per
  stopped/attempted container (`container:<id>` / `stop-container`,
  `stage_id` from the container's `salsa.stage_id` label when it is a
  UUIDv7); one `approvals[]` entry with `gate: "operator-kill"`,
  `approver` = resolved operator principal, `approved_digest` = CAS
  digest of the request envelope acted on. Append via
  `EvidenceStore::append` (chain-head-locked transaction,
  `crates/evidence/src/lib.rs:150-160, 1308-1374`).
- Operator principal resolution: `SALSA_OPERATOR_PRINCIPAL` (the same
  variable `salsa plan` uses for `requester.principal`), validated for
  canonical form (`identity::is_principal`) and required to hold the
  `approve` grant in the repository identity policy
  (`config/identity.v1.toml` via the existing fail-closed
  `load_repository_policy()` loader, `crates/salsa-cli/src/identity_check.rs`)
  — the `kill` verb does not widen the closed action vocabulary.
- HTTP convention: `reqwest` (already a `salsa-cli` dependency) with an
  explicit bounded per-request timeout, matching `plan.rs`'s client use.

### Escalation-gate review

Every SALSA-3-03-01 escalation trigger was checked and none fired:
request-id correlation is deterministic (`target_service_key`); the
selected operation establishes the required boundary (propagating
graceful cancel, probe-verified); all evidence fields reconstruct from
durable sources (CAS + attribution); `salsa.request_id` labels safely
identify containers; a bounded subprocess seam is implementable without
new dependencies; no schema, locked path, `Cargo.lock`, or third-party
dependency change is required.

## Implementation summary (SALSA-3-03-02 … -06)

- `crates/salsa-cli/src/kill.rs` (new): the entire kill switch behind
  four seams (`ContextPort`, `RestatePort`, `ContainerPort`,
  `EvidencePort`) with a pure coordinator (`kill_one`), deterministic
  aggregate-disposition precedence (`aggregate_outcome`), the frozen-v2
  envelope builder (`build_kill_envelope`, defensively re-validated by
  `evidence::validate_declared` before append), production ports
  (Restate admin over `reqwest` with a 10 s bounded timeout, Docker via
  an argument-vector bounded subprocess runner with kill-and-reap on a
  30 s deadline, CAS + attribution lookups over the existing `sqlx`
  pool, `EvidenceStore::append`), and `--all` correlation that accepts
  only parseable UUIDv7 `target_service_key` values.
- `crates/salsa-cli/src/main.rs`: `Kill` subcommand (positional
  request id `required_unless_present = "all"` and
  `conflicts_with = "all"`; `--all`; `--yes`) plus dispatch and clap
  form tests. `--all` without `--yes` and `--yes` without `--all` are
  refused at runtime before any credential, Restate, Docker, or
  database work (boolean flags carry defaults, so clap `requires`
  cannot police them — pinned by test).
- Fixed command order: resolve + authorize operator principal → resolve
  durable request context from the CAS (unknown → exit 2, nothing
  touched) → query `sys_invocation` (zero rows for a known request →
  fail-closed correlation error, exit 1, no mutation, no evidence) →
  all-terminal → no-op exit 0 with no evidence → fence every active
  invocation → enumerate/stop labeled containers (continuing past
  individual failures) → append exactly one evidence record → render.
  An evidence-append failure after fencing exits non-zero with an
  explicit "NOT durably recorded" message.
- New environment knob: `SALSA_RESTATE_ADMIN_URL` (default
  `http://127.0.0.1:9070`); no existing admin-URL convention was found
  in `crates/`.
- No new dependencies, no migrations, no schema or `contracts/`
  changes; `Cargo.lock` untouched.

## Live kill evidence (SALSA-3-03-07, AC #2)

Disposable run submitted from this worktree with the newly built CLI
(`salsa plan docs/tickets/phase-3/SALSA-3-04-daily-spend-ceiling.md
--no-watch`):

```text
request id:    01a22937-614d-7d55-8158-e43782f645ef
invocation id: inv_18wQpIViGusJ0reHIQqKIbwd3NjzgmPkwa
risk tier:     T0
```

Killed mid-flight (~4 s after admission) with
`salsa kill 01a22937-614d-7d55-8158-e43782f645ef`:

```text
fenced restate-invocation:inv_18wQpIViGusJ0reHIQqKIbwd3NjzgmPkwa (cancel acknowledged; cancellation propagates to child invocations and is asynchronous)
no live containers labeled salsa.request_id=01a22937-614d-7d55-8158-e43782f645ef
evidence: kill record appended at seq 164 (record_hash aa221fcd4d50e73171c4a1f1a68f32305037a16417fe5c97513d18e8742bf690)
request 01a22937-614d-7d55-8158-e43782f645ef: killed (fully compensated)
```

(exit 0)

`salsa evidence 01a22937-614d-7d55-8158-e43782f645ef` — the kill
record:

```json
{
  "schema_version": "evidence-envelope.v2",
  "request_id": "01a22937-614d-7d55-8158-e43782f645ef",
  "request_type": "plan",
  "provenance": {
    "workflow_version": "plan.v1",
    "policy_version": "risk-tiers.v0",
    "target_refs": [
      "mario-guerra/salsa@4e41578fc0b67217795b6773f7eaea40a0dbfa8a"
    ]
  },
  "stages": [],
  "compensations": [
    {
      "stage_id": "01a22937-880c-708e-85d9-196a8c242ae5",
      "mutation_ref": "restate-invocation:inv_18wQpIViGusJ0reHIQqKIbwd3NjzgmPkwa",
      "action": "cancel-invocation",
      "result": "compensated",
      "at": "2026-11-29T21:30:34.865980Z"
    }
  ],
  "policy": {
    "risk_tier": "T0",
    "decisions": [
      {
        "decision": "human-approval-required",
        "rule": "operator-kill@risk-tiers.v0",
        "at": "2026-11-29T21:30:34.892910Z"
      }
    ]
  },
  "economics": {
    "model_cost_usd": 0.0,
    "budget_utilization": 0.0
  },
  "approvals": [
    {
      "gate": "operator-kill",
      "approver": "operator/mario-guerra",
      "approved_digest": "sha256:9356149d6b3f3a9ca8f3027d4955f06f42bd62590988d8f199cfded00014473d",
      "granted_at": "2026-11-29T21:30:34.892910Z"
    }
  ],
  "outcome": {
    "status": "abandoned"
  }
}
```

`salsa verify-chain` — green, with the kill record as the chain head:

```text
Evidence chain is clean: 164 records checked; head seq 164 hash aa221fcd4d50e73171c4a1f1a68f32305037a16417fe5c97513d18e8742bf690
```

Digest binding verified: `salsa artifact get
sha256:9356149d6b3f3a9ca8f3027d4955f06f42bd62590988d8f199cfded00014473d`
returns exactly the `request-envelope.v0` document with
`id = 01a22937-614d-7d55-8158-e43782f645ef`.

### Post-kill boundary verification (required change #4)

~20 s after the ack, the Restate admin query shows the root invocation
terminal by cancellation, not by completion:

```json
{
  "id": "inv_18wQpIViGusJ0reHIQqKIbwd3NjzgmPkwa",
  "target": "PlanWorkflow/01a22937-614d-7d55-8158-e43782f645ef/plan",
  "status": "completed",
  "completion_failure": "[409] cancelled"
}
```

`evidence_records` holds exactly one record for the request — the kill
record (seq 164, `outcome.status = "abandoned"`): the workflow's own
evidence append never ran, i.e. no stage completed after the kill.
Guarantee on pinned Restate 1.8.1 (probe- and E2E-verified):
`PATCH /invocations/{id}/cancel` is acknowledged with HTTP 202 (200
also treated as success), the invocation stops at the next suspension
point, cancellation propagates to child invocations
(`PlanningStageService/execute` observed cancelled), an already-running
`ctx.run` side effect drains (at most one trailing
`model_gateway_attribution` row), no subsequent stage starts or
completes, and a cancelled invocation is not resumable. Re-cancel of a
terminal invocation returns HTTP 409, which the kill treats as an
idempotent successful compensation.

### Idempotency and refusal demos (live)

Re-kill of the same request (required change #3 / AC #1):

```text
request 01a22937-614d-7d55-8158-e43782f645ef: already terminal (1 correlated invocation(s), all completed); no-op — nothing fenced, nothing stopped, no evidence appended
```

(exit 0; `verify-chain` head unchanged — nothing appended)

Unknown request id (fail-closed, exit 2):

```text
kill refused: request 0193e5a0-0000-7000-8000-000000000000 has no durable request envelope in the CAS; nothing was fenced and no evidence was appended
```

Malformed id (exit 1): `kill refused: request id "not-a-uuid" is not a
UUIDv7`.

`--all` without `--yes` (AC #3, exit 1):

```text
kill refused: --all terminates every non-terminal request; re-run with --yes to confirm (nothing was fenced)
```

`--yes` without `--all` (exit 1): `kill refused: --yes is only valid
with --all`. A live `--all --yes` run was deliberately NOT executed:
the shared stack may carry non-terminal invocations this ticket did not
create, and killing them is out of bounds. `--all` selection,
deduplication, strict UUIDv7 correlation, and per-request independence
are covered by unit tests over the same coordinator the single-request
path uses.

## Known limitations and residual risks

- **Trailing spend**: the in-flight model call drained after the kill's
  spend snapshot, so the ledger later showed one attribution row
  ($0.148736) while the kill record carries `model_cost_usd: 0.0`. The
  evidence records spend *as of kill time*; the attribution ledger
  remains the authoritative total. This matches the pre-flight-observed
  drain semantics and is inherent to an asynchronous cancel ack.
- **Container stop path not exercised live**: planning runs launch no
  sandbox containers, so the live E2E exercised the "no live
  containers" branch. Stop/enumeration behavior (including partial
  failures and the `container:enumeration` manual-intervention entry)
  is covered by unit tests; the label contract
  (`salsa.request_id`/`salsa.stage_id`) is pinned by literal tests on
  both the producer (`crates/sandbox/src/lifecycle.rs`) and consumer
  (`crates/salsa-cli/src/kill.rs`) sides because a `sandbox` dependency
  edge would have rewritten the frozen `Cargo.lock`.
- **Docker stops are best-effort**: a failed or timed-out `docker stop`
  degrades the aggregate disposition to `manual-intervention-required`
  (or `failed` when nothing succeeded) and is recorded per container in
  the evidence record; it is never silently swallowed.
- **Admin query interpolation**: `/query` has no bind parameters;
  injected values are limited to `Uuid::to_string()` output and a
  constant status literal, so no attacker-controlled text can reach the
  SQL.

## Validation (DoD)

From `crates/` on this worktree:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — green (DB-gated tests remain `#[ignore]`
  as designed; the new kill suite — 17 unit/integration tests plus the
  clap form test — runs without any live dependency).
- `contracts/tests` npm suite not run: nothing under `contracts/`
  changed.
- `Cargo.lock` unchanged; no new dependencies; no migrations; diff
  confined to `crates/salsa-cli/**`, this exit note, and remediation
  row 1.6.
