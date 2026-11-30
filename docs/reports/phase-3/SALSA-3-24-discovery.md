# SALSA-3-24 Discovery: Plan Execution Closure (member SALSA-3-24-D1)

All citations are at ref `842a016` (branch `build/salsa-3-24`). This report
is **discovery evidence only**: it does not authorize implementation. Phase 1
work requires this report's GO decision **and** a subsequent Phase 1 ticket
decomposition. No runtime evidence was written, no approval issued or
consumed, no intake/execution request submitted, no publication, migration,
model-stage invocation, configuration, source, schema, or dependency change
occurred during this member.

## 1. Executive conclusion

**Verdict: GO.**

Every capability SALSA-3-24 requires is reachable through existing,
non-frozen, unlocked interfaces:

- **Per-member, per-dispatch fresh approvals** are already the mechanical
  reality: the approvals single-row CAS binds one digest per row, consumes
  exactly once under a deterministic consumer key that embeds the execution
  request id and `ticket_index`, and replays idempotently on retry/restart
  (§6.3, §6.4). SALSA-2-15 dogfooded exactly this shape (one fresh approval
  per dispatch attempt).
- **Gate GO approvals** are structurally distinct from dispatch approvals
  (free-form gate string, different bound digest, different consumer key)
  and can bind the gated member's report artifact digest (§6.2).
- **Plan→member→execution lineage** is already recorded immutably: the
  execution terminal envelope carries `execution.planning_request_id`,
  `admission.decomposition_digest`, `admission.ticket_index`,
  `admission.ticket_digest` measures, and the planning run's evidence
  carries the consumption narration whose `consumer_key` encodes the
  execution request id and member index (§6.6).
- **Restart-safe, cursor-free reconciliation** is a pure derivation over
  durable records; the owner is named in §6.8. No mutable sequencing cursor
  is needed or proposed.
- **Runs/timeline projection** needs no `contracts/schemas/*` change: queue
  and sub-status spellings live only in `crates/runs` (unlocked), and
  departure from `awaiting-ratification` on dispatch already works today via
  the consumption-narration decision-table row (§6.9).
- **Gate declarations are not machine-encoded today** (§6.1). This is a
  finding, not a blocker: the decomposition member bytes are digest-bound
  (`decomposition_digest` + `ticket_digest`), and the ticket explicitly
  delegates the encoding decision to discovery ("Discovery decides",
  ticket §2.5). A fail-closed grammar extension over the digest-bound
  artifact in unlocked code is not an undocumented side channel.
- **No machine record of D4 dispatches exists** (§6.10, with search
  evidence). The authoritative record is prose: the phase ticket-table
  `*(direct)*` markers and the carried-protocol paragraph in
  `docs/tickets/phase-3/README.md:45-50`. Both paths are unlocked
  documentation; a per-use loop-capability reason can be recorded and
  verified there (git-committed, operator-reviewed), which is what ticket
  §2.6 and AC8 require. No frozen or locked surface is implicated.

No required capability depends on a frozen schema/contract change, locked
file modification, new workflow type, mutable sequencing cursor,
undocumented metadata/side channel, whole-plan approval substitution, weak
lineage matching, or unverifiable D4 reason recording.

## 2. Source-inspection matrix

| Concern | File | Key lines |
|---|---|---|
| CLI command tree, verbs, env names | `crates/salsa-cli/src/main.rs` | 66 (`SALSA_LOCAL_PUBLISH_REPO`), 79–213 (Command enum: version, verify-chain, evidence, approve, check, escalation, migrate, artifact, publish, gh, plan, ticket, kill, runs), 375 (`main` dispatch), 911 (`PLAN_APPROVAL_GATE = "happy-gate"`) |
| CLI plan-dispatch precedent | `crates/salsa-cli/src/plan.rs` | whole file: envelope build (type `plan`), `POST /requests` submit, evidence watch loop |
| Approve plan command | `crates/salsa-cli/src/main.rs` | 1491 (`approve_plan_command`), 1553 (`approve_plan_inner`), 1036 (`plan_digest` locator), 1344 (`plan_digest_at_or_before`), 1600–1604 (digest at/before boundary), 1607–1624 (producer self-approval denial), 1628–1638 (reserve with `happy-gate`) |
| Revoke | `crates/salsa-cli/src/main.rs` | 1651 (`approve_revoke_command`) |
| Evidence/verify-chain CLI | `crates/salsa-cli/src/main.rs` | 823 (`verify_chain_command`), 869 (`evidence_command`), 933–1005 (`LatestEnvelope` v0/v1/v2 version dispatch) |
| Publish CLI | `crates/salsa-cli/src/main.rs` | 2367 (`publish_command`), 2542 (`PublishTarget::Local`), 2610 (local repo env requirement) |
| CLI runs | `crates/salsa-cli/src/runs.rs` | 31–50 (`QueueArg`), 57–63 (summary line incl. `sub_status`), 74 (`runs_command`) |
| Approvals state machine | `crates/approvals/src/lib.rs` | 56 (`ConsumeOutcome`), 68 (`ConsumeResult`), 75 (`ApprovalRow`), 219 (`reserve`), 272 (`consume`), 443 (`consumer_key` helper), 449 (`is_digest`), 463 (`is_principal`) |
| Approvals persistence | `crates/approvals/migrations/0001_approvals.sql` | whole file: `approval_id`, `request_id`, `gate` TEXT, `approved_digest` CHECK `sha256:`+64hex, `state` reserved/consumed/revoked, `consumer_key`, CHECK `(state='reserved') = (consumer_key IS NULL AND state_changed_by IS NULL)` |
| Intake idempotency | `crates/intake/src/lib.rs` | 321 (`submit`), 337 (`ticket_digest`), 344/431–435 (`resolve_resubmission`), 407–408 (digest conflict → 409), 413/468 (`initiate_workflow` → PlanWorkflow only), 1027 (`ticket_digest` fn), 1037 (`duplicate_conflict`) |
| Intake persistence | `crates/intake/src/store.rs` | 25 (`ticket_digest` column), 142–147 (`INSERT … ON CONFLICT (request_id) DO NOTHING`), 207 (dispatch record, same pattern) |
| Execution request + consumer key | `crates/orchestration/src/execution/mod.rs` | 39–61 (`ExecutionRequest`: `request_id`, `planning_request_id`, `approval_id`, `asserted_plan_digest`, `decomposition_digest`, `ticket_index: u32`, `parent_ticket_id`, `target_refs`), 68–74 (`consumer_key()` = `execution:{request_id}:{planning_request_id}:{ticket_index}:{asserted_plan_digest}`) |
| Admission | `crates/orchestration/src/execution/admission.rs` | 51 (`Admission`), 233 (`validate_planning_terminal`: v0 planning terminal, matching request id, `Pending` status, both digests bound among stage artifacts), 281 (`admit`), `binding_measures` (emits `admission.decomposition_digest`, `admission.ticket_index`, `admission.ticket_digest`) |
| Member grammar (N7a) | `crates/orchestration/src/execution/tickets.rs` | 19 (`TicketMember{id,index,bytes,digest}`), 69 (`select_member(parent_id, decomposition, ticket_index)`); grammar has **no gate encoding** |
| Blessed consumption | `crates/orchestration/src/consumption.rs` | 74 (`ConsumedArtifact`), 99 (`consume_verified`: verifying CAS read → digest-asserting approval CAS → `append_consumption` on the **planning** request id) |
| Engine crash-safety | `crates/orchestration/src/execution/engine.rs` | 1–26 (protocol header), 78/97/136/144 (ports), 164 (`ExecutionTerminal`), 255 (`run_execution`), 597 (`admission_failure_envelope`) |
| Routing machine | `crates/orchestration/src/execution/machine.rs` | 32 (`ExecStage`), 115 (`Directive`), 137 (`MachineEvent`), 183 (`ExecutionMachine`), 445 (`TerminalOutcome`), 459 (`EnvelopeIdentity`), 477 (`build_terminal_envelope`: measures incl. `execution.planning_request_id`, `result-tree.v1`) |
| Execution persistence | `crates/orchestration/src/execution/persistence.rs` | 193 (`ExecutionStateRepo`), 207 (`insert_dispatched`), 258 (`complete_operation`), 321 (`completed_operation`), 340 (`claim`), 374 (`completed_operation_for_output_digest`), 427 (`claimed_digest`) |
| Execution tables | `crates/orchestration/migrations/0001_execution_state.sql` | `execution_operations` PK `(request_id, stage_name, attempt)`, one-way dispatched→completed; `execution_claims` PK `(request_id, idempotency_key)` immutable |
| Failure transformer | `crates/orchestration/src/execution/transformer.rs` | 54 (`transform_failed_test_report`) |
| Restate wiring | `crates/orchestration/src/lib.rs` | 114–118 (`ExecutionWorkflow` keyed by request id, handler `execute`), ~461 (service bind: ExecutionWorkflow, PlanningStageService, PlanWorkflow, EvidenceAppendService) |
| Execution driver | `crates/orchestration/src/execution/wiring.rs` | 52 (`ExecutionRuntime`), 691 (`ExecutionDispatchResponse{status,envelope,evidence_seq,evidence_hash}`), 704 (`drive_execution`) |
| Planning workflow | `crates/orchestration/src/workflow.rs` | 221 (`PlanningMachine`), 399 (`finish` → terminal envelope), 1193 (`validate_terminal_envelope`) |
| Evidence store | `crates/evidence/src/lib.rs` | 150 (`append`), 164 (`append_idempotent`: one terminal per request, byte-identical replay), 209 (`append_disposition_resolution`), 325 (`append_consumption`: append-or-return keyed by `approval_id`, fail-closed `ConflictingConsumption`), 415 (`get_by_request_id`), 459 (`verify_chain`), 632 (`validate_declared`) |
| Evidence tables | `crates/evidence/migrations/0001_evidence_store.sql` | `chain_head` singleton cursor; `evidence_records` insert-only (REVOKE/GRANT) |
| Publication | `crates/gh/src/publish.rs` | 54 (`publication_marker`), 59 (`publication_branch` = `salsa/<request-id>`), 74 (`PublishTarget::Local{repository}`), 93 (`PublishContext`), 107 (`PublicationFacts`), 171–365 (`admit_publication` steps 1–10: result-tree claim anchor, replay-or-conflict on the ledger, CAS verify, terminal accepted envelope + passing test + result-tree measure, sole ticket digest, sole target), 367 (`publish`), 783 (`plan_publish` dry-run) |
| Publication ledger | `crates/gh/src/persistence.rs` | 62 (`PublicationTarget::{GitHub,Local}`), 89 (`PublicationRecord`), 319 (`PublicationLedger`), 330 (`insert`), 351 (`get(request_id)`) |
| Publication table | `crates/gh/migrations/0002_publication_target.sql` | `target` CHECK `github|local`; PR columns NULL for local |
| Runs classification | `crates/runs/src/lib.rs` | 45 (`Queue`), 108 (`SubStatus` incl. `ExecutionDispatched`), 349–357 (`has_consumptions`), 560 (`classify_envelope` decision table), 579–583 (pending + consumptions → `in-flight/execution-dispatched`; pending without → `awaiting-ratification/converged`), 591 (accepted execute → `terminal/completed`), 725 (`RunsStore`), 744 (`list`), 826 (`show`), 915 (`spend`), 1040 (`TimelineEvent` incl. `Consumption{consumer_key,…}`), 1338–1430 (consumption harvest with dedupe) |
| Dashboard | `crates/dashboard/src/lib.rs` 64/78/95/110; `crates/dashboard/src/present.rs` 11 (queue severity over the four frozen `Queue::as_str` spellings) |
| Restart harness | `crates/orchestration/tests/live_restate.rs:3` (`crash_resume_has_no_duplicate_stages_or_terminal_append`, ignored, drives `crates/orchestration/scripts/live-crash-resume.sh`); `crates/orchestration/tests/{consumption.rs,execution_state.rs,planning_workflow.rs}`; `infra/compose/planning-endpoint-entrypoint.sh:49` (service registration) |
| Manifests | `crates/Cargo.toml` (18 workspace members, resolver 3); per-crate `Cargo.toml` unchanged; `crates/Cargo.lock` byte-identical (validated §9) |
| Locked paths | `.lockedfiles` (full glob list reproduced in §7) |

## 3. Typed-interface inventory (verbatim from source)

`crates/orchestration/src/execution/mod.rs:39-74`:

```rust
pub struct ExecutionRequest {
    pub request_id: Uuid,
    pub planning_request_id: Uuid,
    pub approval_id: String,
    pub asserted_plan_digest: String,
    pub decomposition_digest: String,
    pub ticket_index: u32,
    pub parent_ticket_id: String,
    pub target_refs: Vec<String>,
}

impl ExecutionRequest {
    pub fn consumer_key(&self) -> String {
        format!(
            "execution:{}:{}:{}:{}",
            self.request_id, self.planning_request_id, self.ticket_index, self.asserted_plan_digest
        )
    }
}
```
(doc comments elided here; field meanings are quoted in §2.)

`crates/approvals/src/lib.rs:219-226, 272-277`:

```rust
pub async fn reserve(
    &self,
    policy: &IdentityPolicy,
    action: Action,
    request_id: &str,
    gate: &str,
    approved_digest: &str,
    approver: &str,
) -> Result<String, ApprovalsError>

pub async fn consume(
    &self,
    approval_id: &str,
    key: &str,
    asserted_digest: &str,
) -> Result<ConsumeResult, ApprovalsError>
```

`crates/orchestration/src/consumption.rs:74-106`:

```rust
pub struct ConsumedArtifact {
    pub approval: approvals::ApprovalRow,
    pub outcome: ConsumeOutcome,
    pub artifact: Artifact,
    pub narration: ConsumptionNarration,
}

pub async fn consume_verified(
    approvals: &Approvals,
    artifacts: &ArtifactStore,
    evidence: &EvidenceStore,
    approval_id: &str,
    consumer_key: &str,
    asserted_digest: &str,
) -> Result<ConsumedArtifact, ConsumptionError>
```

`crates/orchestration/src/execution/admission.rs:281-288` and `:51-68`:

```rust
pub async fn admit(
    request: &ExecutionRequest,
    approvals: &Approvals,
    artifacts: &ArtifactStore,
    evidence: &EvidenceStore,
    registry_toml: &[u8],
) -> Result<(Admission, contracts::EvidenceConsumptionV2), AdmissionError>

pub struct Admission {
    pub target: TargetBinding,
    pub ticket: TicketMember,
    pub ticket_digest: String,
    pub test_command_digest: String,
    pub decomposition_digest: String,
    pub risk_tier: RiskTier,
}
```

`crates/orchestration/src/execution/tickets.rs:19-28, 69-73`:

```rust
pub struct TicketMember {
    pub id: String,
    pub index: usize,
    pub bytes: Vec<u8>,
    pub digest: String,
}

pub fn select_member(
    parent_id: &str,
    decomposition: &[u8],
    ticket_index: usize,
) -> Result<TicketMember, TicketsError>
```

`crates/orchestration/src/execution/engine.rs:164-169, 255-270`:

```rust
pub struct ExecutionTerminal {
    pub outcome: TerminalOutcome,
    pub envelope: Vec<u8>,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}

pub async fn run_execution<D, S, B, E>(
    request: &ExecutionRequest,
    admission: &Admission,
    consumption: Option<EvidenceConsumptionV2>,
    config: &EngineConfig,
    driver: &mut D,
    state: &S,
    blobs: &B,
    evidence: &E,
) -> Result<ExecutionTerminal, EngineError>
where
    D: StageDriver, S: StatePort, B: BlobPort, E: EvidencePort,
```

`crates/orchestration/src/execution/wiring.rs:691-707`:

```rust
pub struct ExecutionDispatchResponse {
    /// `converged`, `escalated`, or `refused` (admission).
    pub status: String,
    /// The appended terminal envelope, parsed for callers.
    pub envelope: serde_json::Value,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}

pub async fn drive_execution(
    request: &ExecutionRequest,
    telemetry: Option<&Telemetry>,
) -> Result<ExecutionDispatchResponse, String>
```

`crates/evidence/src/lib.rs:150, 164-167, 325-328`:

```rust
pub async fn append(&self, envelope_bytes: &[u8]) -> Result<(i64, String), EvidenceError>

pub async fn append_idempotent(
    &self,
    envelope_bytes: &[u8],
) -> Result<(i64, String), EvidenceError>

pub async fn append_consumption(
    &self,
    request_id: &str,
    entry: &EvidenceConsumptionV2,
) -> Result<ConsumptionNarration, EvidenceError>
```

`crates/contracts/src/lib.rs` (consumption/approval wire shapes; serde field
names are the struct field names):

```rust
pub struct EvidenceConsumptionV2 {
    pub approval_id: Uuid,
    pub gate: String,
    pub approved_digest: String,
    pub consumer_key: String,
    pub consumed_at: DateTime<Utc>,
}

pub struct EvidenceApprovalV1 {
    pub gate: String,
    pub approver: String,
    pub approved_digest: String,
    pub granted_at: DateTime<Utc>,
}
```

`crates/gh/src/publish.rs:93-121, 367` and `crates/gh/src/persistence.rs:319-358`:

```rust
pub struct PublishContext<'a> {
    pub request_id: Uuid,
    pub target: PublishTarget<'a>,
    pub policy: &'a IdentityPolicy,
    pub pool: PgPool,
    pub evidence: &'a [Vec<u8>],
    pub scanners: &'a scan::ScannerConfig,
}

pub async fn publish(context: PublishContext<'_>) -> Result<PublicationFacts, PublishError>

impl PublicationLedger {
    pub async fn insert(&self, record: &PublicationRecord) -> Result<(), GhStoreError>
    pub async fn get(&self, request_id: Uuid) -> Result<Option<PublicationRecord>, GhStoreError>
}
```

`crates/runs/src/lib.rs:744, 826, 915` (read-model surface):

```rust
pub async fn list(&self, filter: &RunsFilter) -> Result<Vec<RunSummary>, RunsError>
pub async fn show(&self, request_id: &str) -> Result<Option<RunDetail>, RunsError>
pub async fn spend(&self) -> Result<SpendReport, RunsError>
```

## 4. Flow map (producer → transformer → persistence/evidence → consumer)

```
operator ──salsa plan──▶ intake POST /requests (intake/lib.rs:321)
  └─ identity: ticket_digest (lib.rs:1027) + ON CONFLICT DO NOTHING (store.rs:142-147)
  └─ dispatch: Restate PlanWorkflow/{request_id}/plan/send (lib.rs:468)
PlanWorkflow (orchestration/lib.rs) ──▶ PlanningMachine (workflow.rs:221)
  └─ terminal v0 envelope, append_idempotent (evidence/lib.rs:164)
  └─ artifacts: plan digest (architect/revise stage), decomposition digest
     (tickets stage) — both among stage artifacts (admission.rs:233 checks)
operator ──salsa approve plan──▶ approvals.reserve(happy-gate, plan digest)
  (main.rs:1628-1638) + grant evidence record (main.rs:1434-1449)
dispatcher (today: direct Restate ingress to ExecutionWorkflow; no CLI verb)
  ──ExecutionRequest──▶ ExecutionWorkflow/{request_id}/execute
  └─ drive_execution (wiring.rs:704) ─▶ admit (admission.rs:281)
       └─ consume_verified (consumption.rs:99):
            CAS read ▶ approvals.consume(consumer_key, digest) ▶
            append_consumption on the PLANNING request id
            — the planning run's latest record becomes pending+consumptions
              ⇒ runs queue flips awaiting-ratification → in-flight
              (runs/lib.rs:579-583)
       └─ select_member(parent, decomposition, ticket_index) (tickets.rs:69)
  └─ run_execution (engine.rs:255): insert_dispatched BEFORE runner;
     completion+claims one tx; in-doubt ⇒ escalate, never re-dispatch
  └─ terminal v2 execute envelope (machine.rs:477): measures bind
     execution.planning_request_id, admission.decomposition_digest,
     admission.ticket_index, admission.ticket_digest, result-tree.v1;
     consumptions[] carries the dispatch approval; append_idempotent
operator ──salsa publish <exec-request-id>──▶ gh::publish (publish.rs:367)
  └─ admission steps 1-10 (publish.rs:171-365); local target pushes
     salsa/<request-id>; completion = PublicationLedger row
     (persistence.rs:330), replayed as durable facts on re-invocation
readers: salsa evidence / verify-chain (main.rs:823,869), salsa runs /
  dashboard (runs/lib.rs:744,826; dashboard/present.rs), salsa check
  consistency (consistency crate), publish admission (re-reads evidence)
```

## 5. Consumer matrix

| Payload / surface | Direct consumers | Indirect consumers |
|---|---|---|
| `ExecutionRequest` JSON (Restate ingress body) | `orchestration/src/lib.rs:114-118` handler; `wiring.rs:704` | engine, admission, machine, evidence |
| Approvals rows | `consumption.rs:99`; `main.rs:1628` (reserve), `main.rs:1651` (revoke); consistency checks (`main.rs:2112-2180`); runs timeline `Approval` events (`runs/lib.rs:1040`) | publish approver enrichment (`publish.rs:349-356`) |
| `EvidenceConsumptionV2` (v2 `consumptions[]`) | `evidence/lib.rs:325` (writer), runs classification `has_consumptions` (`runs/lib.rs:349`), runs timeline harvest (`runs/lib.rs:1338-1430`) | queue counting, dashboard, SALSA-3-18/19/20 DTO consumers |
| Execution terminal v2 envelope | `evidence` chain; publish admission (`publish.rs:236-275`); runs `classify_envelope` (`runs/lib.rs:560`); `salsa evidence` | consistency execution checks |
| `TicketMember` / N7a grammar | `admission.rs` (`select_member`) | ticket lint CLI (`salsa ticket lint`) uses its own linter in `salsa-cli/src/ticket.rs` |
| `RunSummary`/`RunDetail`/`SubStatus` | `salsa-cli/src/runs.rs:57-63`; `dashboard/src/present.rs` | external typed DTO consumers via serde round-trip (SALSA-3-18); new labels deserialize as `EscalationGate(label)` in older binaries (`runs/lib.rs:174-183`) — in-workspace consumers upgrade atomically |
| `PublicationRecord` | `publish.rs:171-365` (replay/conflict), `salsa publish` output | operator merge workflow |
| intake `intake_records` | intake API resubmission logic; runs universe (`runs` queries union `intake_records`) | runs `planning` sub-status (E3) |

## 6. Requirement-by-requirement determinations (plan §2 items 1–11)

### 6.1 Evidence payloads encoding plan/members/gates/reports/outcomes/dispositions/publication

- **Plan digest**: sole `artifacts` entry of the last plan-producing stage
  (`architect`/`revise`) in the planning terminal envelope
  (`main.rs:1031-1066`; validated for execution at `admission.rs:233`).
- **Members / member IDs**: NOT in evidence as structure. Members exist as
  digest-bound markdown in the decomposition artifact, parsed fail-closed by
  the N7a grammar (`tickets.rs:69`, boundary `# <PARENT>-<SUFFIX>: `). The
  selected member's identity enters evidence as measures
  `admission.ticket_index=N`, `admission.ticket_digest=…`,
  `admission.decomposition_digest=…` (`admission.rs`, `binding_measures`).
- **Gate declarations**: NOT machine-encoded anywhere. Search evidence:
  `grep -rn "DEFERRED UNTIL" crates/ --include=*.rs` → zero hits;
  `tickets.rs` grammar carries no gate concept; stage contracts
  (`contracts/stages/tickets.v0.json`) specify only the happy-gate-verdict
  input and verdict_spec. Gates exist today solely as plan prose
  (`DEFERRED UNTIL`, `Execution mode` lines inside member sections). Since
  member bytes are digest-bound through `decomposition_digest` and
  `ticket_digest`, a fail-closed parse of a declared gate line from the
  digest-bound artifact (new unlocked grammar code) is evidence-anchored,
  not a side channel. The ticket delegates this decision to discovery.
- **Report artifacts**: a gated member's report is its execution result
  tree: terminal envelope measure `result-tree.v1=<digest>`
  (`machine.rs:477`) plus the durable claim row
  `request:result-tree:v1` (`persistence.rs:340`; key constant
  `machine.rs:27`). That digest is the natural binding target for a gate GO
  approval.
- **Terminal outcomes**: `TerminalOutcome::{Converged{result_tree_digest},
  Escalated{gate,iterations,defects}}` (`machine.rs:445-457`) →
  v2 envelope outcome accepted/escalated.
- **Escalation disposition**: v2 `outcome.disposition`
  (`DispositionResolutionV2`), appended TOCTOU-safe by
  `append_disposition_resolution` (`evidence/lib.rs:209`).
- **Publication completion**: `publication_records` row keyed by execution
  `request_id` (`persistence.rs:319-358`, migration
  `gh/migrations/0002_publication_target.sql`); replay returns durable
  facts (`publish.rs:198-212`). There is no evidence-chain append on
  publication — completion is ledger-backed, queryable read-only.

### 6.2 Approvals binding both source-plan digest and gate report-artifact digest

Yes. `reserve` accepts any non-empty `gate` string and any
`sha256:`+64-hex `approved_digest` (`approvals/lib.rs:219-237`; migration
CHECK). A dispatch approval binds the plan digest under gate `happy-gate`
(precedent `main.rs:1628-1638`); a gate GO approval can bind the gated
member's `result-tree.v1` digest under a distinct gate string (e.g. a
member-gate name). Distinctness is structural: different row, different
gate, different digest, different consumer key. Nothing in the approvals
crate restricts gates to `happy-gate` — that constant lives only in the CLI.

### 6.3 One fresh source-plan-digest-bound approval per member dispatch, enforced across retry/restart

Yes, durably:

- Each approval row transitions `reserved → consumed` exactly once via a
  single-row CAS whose predicate includes `approved_digest`
  (`approvals/lib.rs:272`); replay with the identical
  `(consumer_key, digest)` returns `Replayed`; any other digest is
  `DigestMismatch`, fail-closed.
- The execution consumer key is deterministic from durable request fields
  (`mod.rs:68-74`) and embeds `ticket_index`, so one approval consumed by
  member *i*'s dispatch can never silently cover member *j*: a second
  dispatch (new `request_id`) produces a different consumer key, and the
  CAS refuses a second consumption of an already-consumed row (lost-race /
  already-consumed surfaces as an error, not a reuse).
- Restart: Restate replays the workflow keyed by `request_id`; the same
  deterministic key makes `consume` replay idempotently and
  `append_consumption` append-or-return (`evidence/lib.rs:325`,
  `ConflictingConsumption` on any identity drift).
- Therefore "fresh approval per member dispatch" is not merely possible; it
  is the only shape the machinery permits — an unconsumed fresh row must
  exist for every dispatch, including a retry dispatch after escalation
  (which mints a new `request_id`, hence a new consumer key, hence requires
  a new reservation).

### 6.4 Per-member interpretation vs whole-plan authorization

Supported by all three authorities, no conflicting evidence found:

- **Ticket text**: §2.2 requires "one approval per dispatch, consumption
  chain-recorded" and AC1 demands per-member "approval consumptions …
  visible" (`docs/tickets/phase-3/SALSA-3-24-plan-execution-closure.md`).
- **Implementation**: §6.3 — the CAS consumes a row exactly once; a
  whole-plan approval covering N dispatches is impossible without weakening
  `consume`, which this report does not propose.
- **Precedent**: SALSA-2-15 exit report records one fresh approval minted
  per dispatch attempt (18 attempts, planning request
  `01a21324-265c-778d-8c98-c616aef593e9`), and `approve_plan_inner`'s
  backward digest scan was explicitly built so "a stage-less narration
  record … on top of the terminal plan must not make the plan unapprovable
  for a retry (SALSA-2-15 dogfood glue)" (`main.rs:1592-1599`).

### 6.5 The `implement` intake idempotency key

Identity = `request_id` (client-supplied UUIDv7, primary key) guarded by
`ticket_digest` — sha256 over the canonical serialization of the parsed
request envelope as submitted (`intake/lib.rs:1027`). First-writer-wins
`INSERT … ON CONFLICT (request_id) DO NOTHING` (`store.rs:142-147`); a
resubmission with the same id and digest returns the stored correlation and
re-dispatches only if no invocation was recorded (`lib.rs:344,431-453`); the
same id with a different digest is `duplicate_conflict` → HTTP 409
(`lib.rs:407-408,1037`). Note: intake currently routes **everything** to
`PlanWorkflow` (`lib.rs:468`); `implement` requests are accepted but there
is no intake→ExecutionWorkflow path. The execution-side duplicate guard is
Restate's workflow keying (repeated send to the same `request_id` → 409)
plus the engine's durable operation rows.

### 6.6 Durable records establishing execution-request→plan/member linkage

Immutable and strong (exact digest equality everywhere, no heuristics):

1. Admission validates the planning terminal envelope: request-id match,
   v0 schema, `Pending` (converged) outcome, and **both**
   `asserted_plan_digest` and `decomposition_digest` present among stage
   artifacts (`admission.rs:233`).
2. The consumption narration on the **planning** request's chain carries
   `consumer_key = execution:{exec_id}:{planning_id}:{index}:{plan_digest}`
   (`consumption.rs:99` → `evidence/lib.rs:325`).
3. The execution terminal envelope's measures bind
   `execution.planning_request_id`, `admission.decomposition_digest`,
   `admission.ticket_index`, `admission.ticket_digest`
   (`machine.rs:459-540`), and `consumptions[]` repeats the approval
   binding.
4. `execution_claims`/`execution_operations` rows anchor every artifact
   digest per `(request_id, stage, attempt)` (`persistence.rs:207,340`).

### 6.7 The exact event/state proving per-member publication completion

A `publication_records` row for the member's execution `request_id`
(`persistence.rs:330,351`), target `github` or `local`, binding
`result_tree_digest` equal to the request's `request:result-tree:v1` claim;
insert happens only after the full admission chain (`publish.rs:171-365`)
and the branch/PR (or local ref) side effects; a re-publish of the same
digest adopts the durable facts (`publish.rs:198-205`); a different digest
is a refused conflict (`publish.rs:206-212`). Because publication is keyed
per execution request and each member is its own execution request,
per-member publication requires no change to the gh crate.

### 6.8 Restart-safe evidence-derived reconciliation — owner, no mutable cursor

**Owner: the new dispatch verb's sequencing derivation, implemented as a
read-only library function in `crates/orchestration` (new unlocked module
under `src/execution/`, e.g. a plan-closure sequencer), invoked by the
`salsa-cli` dispatch verb on every invocation.** It is a pure function of
durable records — provably cursor-free:

Inputs (all read-only): the planning request's evidence
(`get_by_request_id`), the decomposition members
(`select_member`/full parse via the N7a grammar over the CAS-resolved,
digest-verified decomposition), every execution request discovered through
the planning chain's consumption narrations (consumer keys encode
`{exec_id, index}`), those requests' evidence records, approvals rows, and
`publication_records`.

Derivation per member index *i*, first match wins:
1. accepted execute terminal exists (measures bind this plan + index) →
   member complete; move to *i+1*;
2. escalated execute terminal without accepted disposition → plan parked on
   escalation; do nothing;
3. consumption narration names index *i* but no terminal envelope exists →
   in-doubt/in-flight; surface, never re-dispatch (mirrors the engine's
   in-doubt rule, `engine.rs:1-26`);
4. member *i* gate-declared and no consumed gate-GO approval binding the
   gated member's report digest → parked; do nothing;
5. otherwise *i* is the next eligible member → require a fresh reserved
   approval and dispatch a new `ExecutionRequest`.

Idempotency under crash/restart at every seam already exists: Restate
request-keyed workflow replay, `insert_dispatched`-before-runner +
one-transaction completion (`engine.rs`), `append_idempotent` byte-identical
terminal replay, approval CAS + deterministic consumer key, publication
ledger replay. The derivation holds no state between invocations, so
restart safety is inherited, not implemented. Residual race: two concurrent
operator invocations could both pass step 5 and dispatch member *i* twice
under two fresh approvals; the damage is bounded (two executions, each
internally consistent and visible in lineage; publication is per-request)
and detectable from the same derivation — this matches the factory's
existing single-operator CLI posture and must be stated in the Phase 1
ticket, not hidden. The existing restart harness
(`orchestration/tests/live_restate.rs:3` +
`orchestration/scripts/live-crash-resume.sh`) is the precedent for AC3's
kill/restart proof.

### 6.9 Runs/timeline projection without touching `contracts/schemas/*`

All five projections are possible; none touch frozen schemas (search
evidence: `grep -rn "awaiting-ratification|sub_status|execution-dispatched"
contracts/` → zero hits; queue/sub-status spellings exist only in
`crates/runs/src/lib.rs:45-193`):

- **Departure from awaiting-ratification**: already works. The dispatch
  consumption narration makes the planning run's latest record
  pending-with-consumptions ⇒ `in-flight/execution-dispatched`
  (`runs/lib.rs:579-583`). Zero code change needed for AC6's first half.
- **Active plan execution & member binding**: `runs show` timeline already
  renders `Consumption` events with `consumer_key` (embedding exec request
  id and member index) (`runs/lib.rs:1040,1338-1430`); execution runs are
  separate rows whose envelopes carry the binding measures. Friendlier
  member labels are a `crates/runs` enhancement (unlocked).
- **Gate parking**: needs a new `SubStatus` variant/label in `crates/runs`
  (unlocked). The serde surface is forward-tolerant: unknown labels
  deserialize as `EscalationGate(label)` (`runs/lib.rs:174-183`); all DTO
  consumers are in-workspace (`salsa-cli/src/runs.rs`,
  `dashboard/src/present.rs`) and upgrade atomically. The "frozen wire
  spelling" comments are crate conventions (SALSA-3-17/18), not
  `contracts/schemas/*` contracts; extending the label set is additive.
- **Historical-converged-plan counting** (gap #35): current count =
  `runs list --queue awaiting-ratification` (`runs/lib.rs:744`); "stops
  growing" is directly observable there. A historical "ever-converged"
  metric, if wanted, derives from full-history scans the `show` path
  already performs — read-only, no schema change.

### 6.10 The authoritative D4/architect-subagent dispatch record

**No machine record exists.** Search evidence at `842a016`:

- `grep -rn "D4" docs/tickets/phase-3/ docs/reports/` → protocol prose
  only: `docs/tickets/phase-3/README.md:45-50` ("Carried protocols:
  factory-first dispatch under D4 (critique GO auto-advances T0/T1; T2+
  plans need operator ratification; tickets marked *(direct)* are
  architect-planned)"), `docs/tickets/phase-3/SCOPE.md:62`, the SALSA-3-24
  ticket itself, and historical mentions in
  `docs/reports/phase-2/escalations.md`.
- `grep -rln "direct)" docs/tickets/phase-3/ docs/reports/phase-3/` →
  ticket-table markers in `README.md` and per-ticket prose
  (`SALSA-3-01`, `SALSA-3-07`, `SALSA-3-09`) — documentation, not data.
- No crate, table, migration, evidence field, or test references D4
  (`grep -rn "D4" crates/ --include=*.rs` → no dispatch-record producer;
  the string does not appear as a persisted field anywhere).

Producers today: the architect's phase README ticket tables and session
records. Readers/enforcers: humans (operator/critique review); none in
code. **The permitted record for the per-use loop-capability reason is this
same documentation channel**: `docs/tickets/phase-3/README.md` (unlocked —
not in `.lockedfiles`, which locks only `docs/tickets/phase-1/*`) and the
mandatory exit note in `docs/reports/phase-3/` (ticket AC8). A per-use
reason recorded there is verifiable (git-committed, reviewed, auditable)
through permitted interfaces; no new machine record, schema, or workflow is
required, and none is invented here. This satisfies the GO condition "D4
reason recording … supported through permitted non-frozen interfaces".

### 6.11 Definitive candidate implementation touch-set

See §7 and §8.

## 7. Locked-path matrix

`.lockedfiles` globs at `842a016`: `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
`.gitignore`, `AGENTS.md`.

| Candidate path | `.lockedfiles` | T3 approval needed |
|---|---|---|
| `crates/salsa-cli/src/main.rs` | unlocked | no |
| `crates/salsa-cli/src/execute.rs` (new) | unlocked | no |
| `crates/salsa-cli/src/runs.rs` | unlocked | no |
| `crates/orchestration/src/execution/mod.rs` | unlocked | no |
| `crates/orchestration/src/execution/closure.rs` (new sequencer module; name illustrative) | unlocked | no |
| `crates/orchestration/src/execution/tickets.rs` (gate-declaration grammar) | unlocked | no |
| `crates/runs/src/lib.rs` | unlocked | no |
| `crates/dashboard/src/present.rs` | unlocked | no |
| `docs/tickets/phase-3/README.md` (D4 reason protocol note) | unlocked | no |
| `docs/reports/phase-3/*` (exit note) | unlocked (builder-writable path) | no |
| `contracts/stages/*` (only if a new stage contract is decided; ticket permits) | unlocked (`contracts/stages` is not in `.lockedfiles`) | no |
| `contracts/schemas/*` | **locked/frozen** | **not proposed** — no modification needed |
| `crates/*/Cargo.toml`, `crates/Cargo.lock` | unlocked but **no change proposed**; no new external dependency is necessary (all machinery is in-workspace) | n/a |

No locked path is proposed for modification. No migration is required: all
needed tables (`approvals`, `evidence_records`, `intake_records`,
`execution_operations`, `execution_claims`, `publication_records`) exist.

## 8. Candidate touch-set and regression-test matrix

| # | Change | Files | Required regression tests |
|---|---|---|---|
| 1 | `salsa execute` dispatch verb: derive next eligible member (sequencer, §6.8), reserve/confirm fresh approval, build `ExecutionRequest`, invoke `ExecutionWorkflow/{id}/execute` via Restate ingress (precedent: `plan.rs` submit/watch; `SALSA-2-15` direct-ingress pattern), render outcome | `crates/salsa-cli/src/main.rs` (Command variant + dispatch arm), new `crates/salsa-cli/src/execute.rs` | CLI unit tests for arg parsing/eligibility errors (pattern: `runs.rs:481+` tests); refusal-path tests without DB |
| 2 | Evidence-derived plan-closure sequencer (pure derivation, §6.8 rules 1–5) | new module under `crates/orchestration/src/execution/`, export in `mod.rs` | Unit tests: complete/parked/in-doubt/escalated/next-eligible derivations over synthetic durable records; restart-replay test reusing `execution_state.rs`/`consumption.rs` harness patterns; kill/restart proof via `live_restate.rs` harness extension (AC3) |
| 3 | Gate-declaration grammar over digest-bound member bytes (fail-closed parse; absent declaration = ungated) | `crates/orchestration/src/execution/tickets.rs` | Grammar tests: declared gate parsed, malformed declaration fails closed, ungated member unaffected (beside existing N7a tests) |
| 4 | Gate GO approval binding: reserve/consume against the gated member's `result-tree.v1` digest with a distinct gate string; consumed exactly once per resume | reuse `crates/approvals` + `crates/orchestration/src/consumption.rs` as-is; CLI surface in touch #1 (or an `approve` subcommand extension in `main.rs`) | Approval CAS tests exist (`approvals` crate); add: gate-GO distinctness test (dispatch approval and gate approval for the same plan cannot substitute for each other — digest mismatch fail-closed) |
| 5 | Runs: gate-parked sub-status + member-binding presentation | `crates/runs/src/lib.rs`, `crates/salsa-cli/src/runs.rs`, `crates/dashboard/src/present.rs` | Extend decision-table tests (`runs/lib.rs:1600+` pattern: `pending_with_consumptions_is_in_flight_execution_dispatched`); serde round-trip of the new label; dashboard severity mapping |
| 6 | D4 reason protocol: documentation requirement (per-use reason named in the phase README ticket row and exit note) | `docs/tickets/phase-3/README.md`, exit note in `docs/reports/phase-3/` | n/a (documentation; verified by review) |
| 7 | Per-member publication: **no code change** (per-execution-request already, §6.7); the verb/exit note surface publication status via `PublicationLedger::get` | — | Existing `gh` tests cover replay/conflict; add one sequencer test asserting a published member is classified complete |

Payload-consumer regression obligations (plan §7 cross-boundary): any
change to `SubStatus`/`RunSummary` must run `crates/runs` tests plus
`salsa-cli` runs tests plus dashboard tests (all in-workspace); no external
consumer exists at this ref. No producer change to contracts, evidence
envelope shapes, approvals schema, intake API, engine protocol, or
publication ledger is proposed, so their existing suites are regression
gates, not rewrite targets.

## 9. Validation record (plan §4)

- Sole changed file: `docs/reports/phase-3/SALSA-3-24-discovery.md`
  (verified via `git status --porcelain` before commit).
- `cargo fmt --check` from `crates/`: recorded in the member's final
  report; run read-only (no tracked-file mutation; `Cargo.lock`
  byte-identical).
- No `contracts/schemas/*` modification proposed (§7).
- No `Cargo.toml`/lockfile change proposed; no new external dependency
  necessary (§7).
- Non-mutation: no runtime evidence written, no approval issued/consumed,
  no intake/execution submission, no publication, merge, model-stage
  invocation, migration, configuration, or source change. The live factory
  database and Docker stack were never contacted.

## 10. Open architecture questions for the Phase 1 decomposition

1. Exact spelling of the machine-readable gate-declaration line in
   decompositions (grammar of touch #3) — discovery establishes feasibility
   and the digest-bound anchor, not the surface syntax.
2. Whether the dispatch verb's gate-GO approval is minted through a new
   `salsa approve` subcommand or inside the execute verb — both are
   unlocked CLI surface; §6.2 semantics are identical.
3. Presentation depth of member binding in `runs show` (raw consumer keys
   are already visible; friendlier labels are optional scope).

**GO.**
