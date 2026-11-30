# SALSA-3-24 Implementation Discovery (member SALSA-3-24-P1DISCOVERY)

Addendum to the accepted architectural discovery
(`docs/reports/phase-3/SALSA-3-24-discovery.md`, merged f942b49). All
citations in this report were re-verified by reading the cited files at the
pinned target ref `69755eac58e5981955e6ea7b6739f32692091027` on branch
`build/salsa-3-24`. This member is read-only: no implementation code was
started, no runtime evidence written, no approval issued or consumed, no
request submitted, no publication, migration, schema, dependency, or
configuration change occurred. The existing discovery report is unmodified.

## 1. Scope and method

This report resolves the implementation interfaces for `SALSA-3-24-T1`
through `SALSA-3-24-T6` per the converged plan (`plan-salsa-3-24-impl.md`,
Execution rules + P1DISCOVERY §2). It builds on the accepted discovery's §6
determinations and §7 locked-path matrix; it does not re-litigate them.
Where this report found a delta against the prior report (taken at the
older ref `842a016`), the delta is called out explicitly (§8: the alerter
crate is a SubStatus consumer the prior report did not list).

## 2. CLI interfaces (command tree, parsing, error conventions)

- Command enum: `crates/salsa-cli/src/main.rs:79-209` — variants `Version`,
  `VerifyChain` (87), `Evidence` (94), `Approve` (108), `Check` (113),
  `Escalation` (118), `Migrate` (123), `Artifact` (128), `Publish` (139),
  `Gh` (157), `Plan` (163), `Ticket` (178), `Kill` (186), `Runs` (201).
  The new `Execute` variant (T2) is an additive clap variant here.
- `ApproveCommand` subcommands: `main.rs:248-271` — `Plan { request_id,
  --approver, --resolve-escalation, --digest }` (250-262) and `Revoke
  { approval_id, --by }` (264-270). The gate-GO operation (T3) extends this
  enum per the ticket §6 Amendment ("a `salsa approve` subcommand
  extension, not logic inside the execute verb").
- `RunsCommand` subcommands (`Show`, `Spend`): `main.rs:211+`; parent
  `Runs` flags use `args_conflicts_with_subcommands = true` (`main.rs:197`).
- Error conventions: commands return `std::process::ExitCode`;
  failures print `<verb> failed[ for <id>]: <reason>` to stderr and return
  `ExitCode::FAILURE` (e.g. `approve_plan_command` at `main.rs:1535-1544`,
  env-missing refusal at `main.rs:1498-1502`); database URL comes from
  `FACTORY_WRITER_DATABASE_URL` (`main.rs:62` `DATABASE_URL_ENV`). Clap
  usage errors exit 2 (clap default, relied on at `main.rs:196-199`).
- Local publish repository env: `SALSA_LOCAL_PUBLISH_REPO`
  (`main.rs:66`, publish target doc 136, `PublishTargetArg` 317).
- Dispatch-precedent verb: `salsa plan` (`crates/salsa-cli/src/plan.rs`)
  builds a `request-envelope.v0`, POSTs `{intake}/requests`
  (`plan.rs:300-302`), then watches the evidence store for the terminal
  record (`plan.rs:325` `watch`, polling `POLL_INTERVAL = 30s`, cap
  `WATCH_LIMIT = wall budget + 660s`, `plan.rs:30-34`). The execute verb
  reuses this watch pattern against the execution request id.
- Operator identity policy loading precedent (fail closed before any
  store): `main.rs:1505-1511` (`identity_check::load_repository_policy`).

## 3. Direct Restate ingress for `ExecutionWorkflow` (T2)

- Workflow definition: `crates/orchestration/src/lib.rs:114-141`.
  `#[workflow(name = "ExecutionWorkflow")]` (117), handler
  `#[handler(name = "execute")]` (119-123) takes
  `Json(request): Json<execution::ExecutionRequest>` and returns
  `Json<execution::wiring::ExecutionDispatchResponse>`. The handler
  rejects any body whose `request_id` differs from the workflow key:
  `if ctx.key() != request.request_id.to_string()` → `TerminalError`
  (`lib.rs:125-129`). Service bind: `lib.rs:461`.
- **URL shape**: `POST {ingress}/ExecutionWorkflow/{request_id}/execute`
  (synchronous) or `POST …/execute/send` (durable async submission). The
  in-repo precedent for the async send form is intake's PlanWorkflow
  dispatch: `crates/intake/src/lib.rs:463-490` — doc comment at 463-467
  states the submission form `POST {ingress}/PlanWorkflow/{request_id}/
  plan/send` and the identity semantics: "Restate keys the workflow by the
  request id: a repeated send does not start a second workflow and its
  idempotent response is surfaced verbatim." The synchronous call form is
  exercised by the live harness: `orchestration/scripts/
  live-crash-resume.sh:76,80` (`POST http://127.0.0.1:8080/PlanWorkflow/
  ${ID}/plan`). Ingress base URL env: `SALSA_RESTATE_INGRESS_URL`
  (`intake/src/lib.rs:291-293`; compose binding
  `infra/compose/docker-compose.yml:62` → `http://restate:8080`;
  host-side harness value `http://127.0.0.1:8080`,
  `orchestration/scripts/plan-ticket.sh:179`).
- **Request serialization**: the body is the serde-JSON `ExecutionRequest`
  (`orchestration/src/execution/mod.rs:38-61`,
  `#[serde(deny_unknown_fields)]` at 38): fields `request_id: Uuid`,
  `planning_request_id: Uuid`, `approval_id: String`,
  `asserted_plan_digest: String`, `decomposition_digest: String`,
  `ticket_index: u32` (zero-based), `parent_ticket_id: String`,
  `target_refs: Vec<String>` (exactly one `repository@pinned-ref` entry is
  admitted, mod.rs:58-59; enforced by `parse_sole_target`,
  `admission.rs:287`).
- **Identity semantics (deterministic request IDs)**: `request_id` is
  "minted by the dispatching caller as UUIDv7 and stable across replays"
  (`mod.rs:33-36`). The execute verb mints it once per dispatch decision
  and MUST reuse the same id for any resubmission of the same decision —
  Restate workflow keying makes resubmission idempotent (cited above), the
  handler key-check makes a body/key mismatch a terminal refusal, and the
  engine's durable rows make a replayed invocation converge on
  byte-identical evidence (`lib.rs:105-113` doc,
  `engine.rs:1-26` protocol).
- **Timeout behavior**: the synchronous call holds the HTTP response open
  for the whole execution. SALSA-2-15 surfaced Restate's default 1 m
  inactivity / 10 m abort limits and raised service timeouts to 75 m at
  deployment registration (`docs/reports/phase-2/SALSA-2-15-exit-report.md`
  §4 item 6, commit `dede159`); executions run tens of minutes. The
  implementation therefore uses the `/send` (durable async) form plus the
  existing evidence watch pattern (`plan.rs:325`), bounding the CLI's own
  HTTP interaction to the submission acknowledgment.
- **Reconciliation mechanism for uncertain submission** (plan T2): all
  facts are durable and queryable without resubmission —
  1. the planning chain's consumption narration whose `consumer_key`
     embeds the execution request id and member index
     (`evidence/src/lib.rs:325-415` `append_consumption`; key format
     below §4) proves admission consumed the approval;
  2. the approval row state via `Approvals::get`
     (`approvals/src/lib.rs:365`) / `for_request` (375) distinguishes
     still-reserved (nothing happened) from consumed;
  3. execution operation/claim rows (`orchestration/src/execution/
     persistence.rs:207` `insert_dispatched`, 321 `completed_operation`,
     427 `claimed_digest`) and the terminal envelope on the execution
     request's own chain (`evidence::get_by_request_id`, lib.rs:415)
     locate progress;
  4. the engine classifies a dispatched-without-completion row as
     IN-DOUBT and escalates rather than re-running
     (`engine.rs:8-12`).
  On uncertainty the verb re-reads these facts under the deterministic
  request id; it never mints a replacement request or approval (plan
  Execution rules; T2 §2). Resubmitting the identical body to the same
  workflow key is the only permitted retry and is idempotent by the cited
  Restate keying.

## 4. Approvals: reserve/consume APIs, selection predicates, narration

- Row shape: `ApprovalRow { approval_id, request_id, gate,
  approved_digest, approver, state, consumer_key, state_changed_by }`
  (`crates/approvals/src/lib.rs:75-87`); states
  `Reserved/Consumed/Revoked` (26-30). Persistence:
  `approvals/migrations/0001_approvals.sql` — `gate TEXT NOT NULL`,
  `approved_digest` CHECK `^sha256:[0-9a-f]{64}$`, state CHECK, and
  `CHECK ((state = 'reserved') = (consumer_key IS NULL AND
  state_changed_by IS NULL))`.
- `reserve(policy, action, request_id, gate, approved_digest, approver)
  -> approval_id` (`lib.rs:219-260`): rejects empty gate (229-231),
  non-digest (232-234), non-principal (235-237), actions other than
  `Approve`/`ResolveEscalation` (238-244); policy check precedes the
  insert (245).
- `consume(approval_id, key, asserted_digest) -> ConsumeResult`
  (`lib.rs:272-334`): single-row CAS `WHERE … state = 'reserved' AND
  approved_digest = $3` (288-295); zero-row classification: revoked →
  lost race (313-315), digest mismatch fail-closed before replay
  detection (316-321), same-key same-digest replay →
  `ConsumeOutcome::Replayed` (323-328), anything else lost race (329).
  Key must be non-empty and not `"revoked"` (277-282).
- `revoke` (`lib.rs:335`), `get` (365), **`for_request(request_id) ->
  Vec<ApprovalRow>` oldest-first (375-386)**.
- **Additive read API needed? NO.** `for_request` already returns every
  approval row for the planning request with full `gate`,
  `approved_digest`, and `state` fields (375-386). The execute verb's
  exact reserved-approval lookup is a pure in-process filter over that
  result: `state == Reserved && gate == PLAN_APPROVAL_GATE &&
  approved_digest == derived_plan_digest`. Zero matches → refuse
  (no approval); more than one match → refuse (ambiguous; never choose by
  recency, plan T2 §2); exactly one → selected `approval_id`. The same
  call serves the gate-GO lookup with `gate == <member gate>` and
  `approved_digest == <result-tree digest>`. No new approvals API, SQL, or
  migration is required; consumers of the filter are the execute verb and
  the gate-GO approve subcommand (both `crates/salsa-cli`).
- Dispatch-approval source: `salsa approve plan` reserves under gate
  `PLAN_APPROVAL_GATE = "happy-gate"` (`salsa-cli/src/main.rs:911`)
  against the located plan digest (`approve_plan_inner`,
  `main.rs:1551-1646`: digest located by backward scan
  `plan_digest_at_or_before`, 1600-1606 via 1344; producer self-approval
  denied 1613-1619; reserve at 1627-1637; grant evidence appended
  1641-1649). The request_id on the row is the **planning** request id.
- **Admission-time consumption (ownership)**: the CLI never consumes.
  `admit` (`orchestration/src/execution/admission.rs:281-300`) calls the
  sole blessed path `consume_verified`
  (`orchestration/src/consumption.rs:99-146`): (1) verifying CAS read of
  the asserted digest (108-115), (2) digest-asserting approval CAS
  (118-121), (3) narration append-or-return keyed by `approval_id`
  (136-140) — appended to **`approval.request_id`**, i.e. the planning
  request's chain (138). This satisfies the plan's normative ownership
  model verbatim.
- **Deterministic dispatch consumer key**:
  `ExecutionRequest::consumer_key()` =
  `execution:{request_id}:{planning_request_id}:{ticket_index}:{asserted_plan_digest}`
  (`mod.rs:62-75`).
- **Narration semantics**: `append_consumption`
  (`evidence/src/lib.rs:325-415`): one global chain-head lock plus an
  approval-scoped advisory lock (333-341), append-or-return for a
  semantically identical entry (original `consumed_at` preserved,
  360-377), `ConflictingConsumption` on any identity-field drift
  (378-387). Entry validation: UUIDv7 approval id, non-empty gate,
  sha256 digest, non-empty consumer key
  (`validate_consumption_entry`, lib.rs:996-1010).
- Wire shape `EvidenceConsumptionV2 { approval_id, gate, approved_digest,
  consumer_key, consumed_at }` (`contracts/src/lib.rs:838-847`,
  `deny_unknown_fields`); carried in v2 envelopes' optional
  `consumptions` (825). No wire change needed for any gate string.

## 5. Gate-GO approvals (T3)

- **Arbitrary gate strings: CONFIRMED supported.** The approvals crate
  constrains `gate` only to non-empty (`approvals/src/lib.rs:229-231`);
  the table stores `gate TEXT NOT NULL` with no value CHECK
  (`0001_approvals.sql`); narration validation requires only non-empty
  (`evidence/src/lib.rs:1000-1002`). `"happy-gate"` is a CLI constant
  (`main.rs:911`), not a subsystem restriction. A member-specific gate
  identifier is a valid gate value end-to-end.
- **Reservation**: `reserve(policy, Action::Approve, planning_request_id,
  <gate identifier>, <result-tree digest>, approver)`
  (`approvals/src/lib.rs:219`). Binding to the planning request id keeps
  `for_request` the single lookup surface and routes the consumption
  narration onto the planning chain (consumption.rs:138 appends to
  `approval.request_id`).
- **Consumption + narration**: through the existing blessed path
  `consume_verified` (`consumption.rs:99`) with
  `asserted_digest = <result-tree digest>`. Step 1's verifying CAS read
  succeeds because the accepted member's result-tree archive is in the
  CAS: publication admission performs exactly that verifying read today
  (`gh/src/publish.rs:253-269`), anchored by the
  `request:result-tree:v1` claim (`RESULT_TREE_CLAIM_KEY`,
  `orchestration/src/execution/machine.rs:27`; claim written atomically
  with the passing test completion, `engine.rs:19-26`; read back via
  `ExecutionStateRepo::claimed_digest`, `persistence.rs:427`).
- **Deterministic gate-GO consumer key** (selected):
  `gate-go:{planning_request_id}:{ticket_index}:{gate}:{result_tree_digest}`
  — deterministic from durable facts only (no fresh UUID), distinct by
  construction from every dispatch key (prefix `execution:` vs
  `gate-go:`), and satisfying both key constraints (non-empty,
  ≠ `"revoked"`: approvals/lib.rs:277-282; non-empty:
  evidence/lib.rs:1006-1008). Replay with the same key+digest is
  idempotent (`Replayed`, approvals/lib.rs:323-328); the narration
  append-or-returns (evidence/lib.rs:360-377).
- **Domain isolation is structural**: a dispatch approval binds the plan
  digest under `happy-gate`; a gate-GO approval binds the result-tree
  digest under the member gate. Cross-substitution fails closed on the
  digest-asserting CAS (`DigestMismatch`, approvals/lib.rs:316-321)
  before any replay softening.
- The accepted member's result-tree digest is durably derivable from the
  execution terminal envelope measure `result-tree.v1=<digest>`
  (`machine.rs:523`) and the claim row (`persistence.rs:427`); terminal
  measures also bind `execution.planning_request_id` (machine.rs:516-519),
  `admission.decomposition_digest`, `admission.ticket_index`,
  `admission.ticket_digest` (`admission.rs:69-77` `binding_measures`;
  threaded at `machine.rs:468,516`).

## 6. Gate declaration grammar (selected, T1)

**Selected grammar** (per ticket §6 Amendment constraints — single
dedicated line, digest-bound member section, fail-closed):

```text
Gate: <non-empty gate identifier>
```

- Recognition: a line whose exact prefix is `Gate: ` (after stripping the
  trailing `\n`/`\r\n` the same way the member parser strips boundaries,
  `tickets.rs:82-84`) appearing **inside the canonical byte range of one
  member section**. Member sections and their exact byte ranges are
  already computed fail-closed by the N7a parser:
  `crates/orchestration/src/execution/tickets.rs:69-135`
  (`select_member`; boundary detection 82-99, member byte extraction
  121-134, digest over exact canonical bytes 127-128). The gate parser is
  a new function over `TicketMember::bytes` (`tickets.rs:19-28`) in the
  same module — the grammar seam.
- Identifier: one or more non-whitespace characters after the single
  mandatory space; trailing content after whitespace is a malformed
  declaration (unrecognized modifier), not ignored.
- Fail-closed rules (plan T1 §2): absent line → ungated; duplicate `Gate:`
  lines in one member → syntax error; `Gate:` with empty/whitespace
  identifier → syntax error; malformed delimiter (e.g. `Gate:x`,
  `gate: x`) is simply not the recognized prefix and — to honor "reject
  malformed delimiters … rather than silently treating malformed content
  as ungated" — any line whose first token case-insensitively equals
  `gate:` but that does not match the exact grammar is a syntax error.
  Lines outside member byte ranges (the preamble before the first
  boundary, `tickets.rs:77-99`) are never gate declarations; a
  declaration found only in the preamble is rejected by construction
  because parsing operates on member bytes.
- Evidence anchoring: member bytes are digest-bound through
  `admission.ticket_digest` and `admission.decomposition_digest`
  (admission.rs:69-77), so the parsed gate is a pure function of
  digest-bound artifacts — consistent with the accepted discovery §6.1.
- Collision note: no existing decomposition content uses this spelling as
  a line prefix (`grep -rn '^Gate: ' docs/ crates/ contracts/` at this
  ref → zero hits), so fail-closed introduction breaks no historical
  artifact parse (historical artifacts are re-parsed only if re-executed).

## 7. Publication ledger and the pure sequencer boundary (T1/T2)

- `PublicationRecord { request_id, result_tree_digest, branch, head_sha,
  target, pr_number, pr_url, comment_id, created_at }`
  (`gh/src/persistence.rs:89-100`); `PublicationTarget::{GitHub, Local}`
  (62-66); `PublicationLedger::{insert, get(request_id), all}`
  (319-366+). Table: `gh/migrations/0002_publication_target.sql`.
- Exact-match progression inputs: publication is keyed by the execution
  `request_id` and binds `result_tree_digest`; replay admits identical
  digest (`publish.rs:239-246`), different digest is a refused conflict
  (247-251); admission re-derives the digest from the claim
  (`publish.rs:227-235`) and cross-checks the terminal envelope measure
  (280-296) and passing test stage (297-301). The sequencer's "exactly
  published" predicate is therefore: a `PublicationRecord` exists with
  `request_id == <member's accepted execution request>` AND
  `result_tree_digest == <that request's accepted result-tree digest>`.
- **Dependency cycle: orchestration → gh is impossible and not needed.**
  `gh` depends on `orchestration` (`crates/gh/Cargo.toml:21`:
  `orchestration = { path = "../orchestration" }`; used for
  `ORCHESTRATION_PRINCIPAL`, `RESULT_TREE_CLAIM_KEY`,
  `ExecutionStateRepo` — `gh/src/publish.rs:28`), so the reverse edge
  would be a cycle. `orchestration`'s dependency list
  (`crates/orchestration/Cargo.toml:9-23`) contains no `gh`. The
  sequencer therefore takes publication facts as a **typed input struct**
  (e.g. `{ request_id: Uuid, result_tree_digest: String }` per member
  lineage) defined in orchestration; the adapter is `salsa-cli`, which
  already depends on `gh`   and queries
  `PublicationLedger::get` (persistence.rs:351) per discovered execution
  request before invoking the sequencer (`salsa-cli/Cargo.toml:23`:
  `gh = { path = "../gh" }`). Precedent that read models copy
  facts across crate boundaries instead of linking: `runs` queries the
  `approvals` table by raw SQL with no approvals-crate dependency
  (`runs/src/lib.rs:250`, `runs/Cargo.toml:11-17`).

## 8. Runs read-model extension and ALL consumers (T4)

- `SubStatus` enum: `crates/runs/src/lib.rs:108-134` (variants incl.
  `ExecutionDispatched` 119, `EscalationGate(String)` 125). Frozen wire
  spellings: `label()` `lib.rs:139-153`. `Serialize` writes the label
  (162-166). **`Deserialize` fallback verified at this ref**:
  `lib.rs:168-193` — reserved labels map to variants (177-187); any other
  string deserializes as `EscalationGate(value)` (**lib.rs:188**). (The
  prior report's `174-183` has drifted to `168-193` at this ref; the
  semantics are unchanged.) New labels (`publication-parked`,
  `gate-parked` — exact spellings decided in T4) are therefore additive
  and forward-tolerant for typed DTO consumers; their only exhaustive
  match is `label()` itself, which T4 extends.
- Classification decision table: `classify_envelope` `lib.rs:560-610`;
  pending+consumptions → `InFlight/ExecutionDispatched` (579-580);
  pending without → `AwaitingRatification/Converged` (582) — the
  awaiting-ratification departure on dispatch narration already works and
  must be preserved; accepted execute → `Terminal/Completed` (591);
  accepted disposition → `InFlight/ResolutionAccepted` (589).
  `has_consumptions` `lib.rs:350`.
- Read surface: `RunsStore::{list, show, spend}` (`lib.rs:744, 826, 915`);
  universe = `evidence_records UNION intake_records` (265-266); approvals
  harvested by raw SQL (250, 1149). Timeline:
  `TimelineEvent::Consumption { consumer_key, … }` (`lib.rs:1074`, harvest
  push 1418, consumer-key visibility test 2234) — raw consumer keys are
  the member binding the Amendment accepts.
- **Consumers that must compile/pass with new labels (complete list at
  this ref, from `grep -rln SubStatus crates/`):**
  1. `crates/runs/src/lib.rs` (producer; `label()` exhaustive match
     139-153; decision-table tests 1671, 1690);
  2. `crates/runs/tests/runs_postgres.rs` (integration);
  3. `crates/salsa-cli/src/runs.rs` — renders `sub_status` via `Display`
     in the plain line (57-63) and JSON; tests 481-556;
  4. `crates/dashboard/src/lib.rs` — DTO field `sub_status: String`
     (289), populated via `.label()` (308); badge test 1075;
  5. `crates/dashboard/src/present.rs` — severity maps **queue** strings
     only (14-22), so new sub-statuses need no severity change unless T4
     opts to style them;
  6. **`crates/alerter/src/checks/queue.rs` — NEW since the prior
     report**: imports `SubStatus` (line 6) and matches by equality only
     (`== SubStatus::Unreadable`, line 50; test fixtures 115-220).
     Additive variants compile without change, but alerter tests are part
     of T4's regression gate;
  7. `crates/alerter/tests/engine.rs` (fixtures only).
  No consumer outside the workspace exists; no `contracts/schemas/*` file
  mentions queue/sub-status spellings (re-verified:
  `grep -rn "sub_status\|awaiting-ratification" contracts/` → zero hits).
- `QueueArg` CLI mapping: `salsa-cli/src/runs.rs:31-52` (queues only —
  untouched by sub-status additions).
- Publication/gate parking inputs: runs may read `publication_records` by
  raw SQL exactly as it reads `approvals` (precedent `lib.rs:250`) or
  derive from the T1 decision model via the CLI; either path is additive
  and schema-free. No projection-only mutable state is introduced.

## 9. Orchestration execution interfaces (verified verbatim at this ref)

- `ExecutionRequest` + `consumer_key()`:
  `orchestration/src/execution/mod.rs:38-75` (§3 above).
- Admission: `admission.rs` — `Admission { target, ticket, ticket_digest,
  test_command_digest, decomposition_digest, risk_tier }` (51-68);
  `binding_measures(ticket_index)` (69-77);
  `validate_planning_terminal` (233-276): request-id match (242-247),
  converged = v0 `Pending` (248-254), both digests among stage artifacts
  (255-274), returns the planning risk tier (275); `admit` (281-300):
  `validate_request` → sole target → `consume_verified` with
  `request.consumer_key()`.
- Member selection: `tickets.rs:69-135` (§6 above); errors fail closed
  (31-43): `NotUtf8`, `PreambleMismatch`, `NoMembers`,
  `DuplicateMemberId`, `IndexOutOfRange`.
- Engine: crash-safety protocol `engine.rs:1-26` (dispatch-before-runner,
  in-doubt escalation, one-transaction completion+claims, byte-identical
  terminal rebuild); `ExecutionTerminal` (164); `run_execution` (255).
- Terminal envelope: `machine.rs` — `TerminalOutcome::{Converged{
  result_tree_digest}, Escalated{gate, iterations, defects}}` (445-456);
  `EnvelopeIdentity` (458-472); `build_terminal_envelope` (477+), measures
  `execution.planning_request_id` (516-519), `result-tree.v1` (523);
  `RESULT_TREE_CLAIM_KEY` (27).
- Persistence: `persistence.rs` — `ExecutionStateRepo` (193),
  `insert_dispatched` (207, `ON CONFLICT DO NOTHING` + state
  classification 217-252), `complete_operation` (258), `completed_operation`
  (321), `claim` (340), `completed_operation_for_output_digest` (374),
  `claimed_digest` (427). Tables:
  `orchestration/migrations/0001_execution_state.sql`.
- Dispatch response: `wiring.rs:691-702`
  `ExecutionDispatchResponse { status, envelope, evidence_seq,
  evidence_hash }` with status strings `converged`/`escalated` (773-776)
  or admission refusal path (743-746); `drive_execution` (704-790)
  resolves `ExecutionRuntime::from_env` (52-105: required
  `SALSA_REPOSITORY_ROOT`, `SALSA_CHECKOUT_ROOT`,
  `SALSA_STAGE_CONTRACT_ROOT`, `SALSA_ARTIFACT_DATABASE_URL`,
  `FACTORY_WRITER_DATABASE_URL`, `SALSA_ATTRIBUTION_DATABASE_URL`) —
  server-side only; the CLI never calls `drive_execution` directly.
- Escalation disposition: `evidence/src/lib.rs:209`
  `append_disposition_resolution`; runs `has_disposition` consumption in
  the decision table (`runs/src/lib.rs:586-589`).

## 10. Durable query interfaces for the sequencer input (T1)

All read-only, all existing:

| Fact | Interface |
|---|---|
| Planning terminal + consumption narrations | `EvidenceStore::get_by_request_id(planning_id)` (`evidence/src/lib.rs:415-433`, repeatable-read read-only txn) |
| Plan digest (converged) | backward scan precedent `plan_digest_at_or_before` (`salsa-cli/src/main.rs:1344`; used at 1600-1606) |
| Decomposition members | CAS read of `decomposition_digest` + `select_member` / full N7a parse (`tickets.rs:69`) |
| Execution lineage | consumer keys `execution:{exec_id}:{planning_id}:{index}:{plan_digest}` parsed from the planning chain's `consumptions[]` (`contracts/src/lib.rs:838-847`; format `mod.rs:68-74`) |
| Execution terminals | `get_by_request_id(exec_id)`; outcome/measures per `machine.rs:477+` |
| Escalation state/disposition | v2 `outcome.escalation` / `outcome.disposition` (`contracts/src/lib.rs:850-862`; `evidence/src/lib.rs:209`) |
| Result-tree claims | `ExecutionStateRepo::claimed_digest(exec_id, "request:result-tree:v1")` (`persistence.rs:427`; key `machine.rs:27`) |
| Approval records | `Approvals::for_request(planning_id)` (`approvals/src/lib.rs:375`), `get` (365) |
| Consumption narrations | same planning-chain records (append semantics `evidence/src/lib.rs:325-415`) |
| Publication records | `PublicationLedger::get(exec_id)` (`gh/src/persistence.rs:351`) — supplied to the sequencer as input structs (§7) |

## 11. Restart/kill test harness and fixture strategy (T5)

- Harness entry: `orchestration/tests/live_restate.rs:1-12` — ignored test
  `crash_resume_has_no_duplicate_stages_or_terminal_append` driving
  `orchestration/scripts/live-crash-resume.sh`.
- Script mechanics (`live-crash-resume.sh`): migrations applied directly
  (41-45), `planning-endpoint` built and launched with a
  deterministic fake model provider (`scripts/fake-openai.py`, line 47),
  Restate server launched and health-polled (48-50), endpoint
  registered via admin `POST :9070/deployments` (64-67), kill/restart at
  the endpoint boundary via `stop_endpoint`/`start_endpoint` with an
  evidence-commit failpoint env `SALSA_EVIDENCE_COMMIT_FAILPOINT` (52-62,
  78), requests POSTed to the ingress with fixed UUIDv7 ids (74-80).
- Non-live deterministic suites (fixture precedent):
  `orchestration/tests/consumption.rs` (444 lines),
  `orchestration/tests/execution_state.rs` (448 lines),
  `orchestration/tests/planning_workflow.rs` — database-backed, no
  Restate.
- **Multi-member fixture strategy**: a synthetic N7a decomposition
  markdown with ≥2 members (pattern: the `DOC` fixture in
  `tickets.rs:140-143`), one member carrying a `Gate:` line; stored in the
  CAS to mint real digests; planning terminal envelope fixture binding
  plan+decomposition digests among stage artifacts (shape validated by
  `admission.rs:233`); approvals reserved through the real crate;
  execution terminals and claims written through `ExecutionStateRepo` and
  `EvidenceStore` exactly as `execution_state.rs`/`consumption.rs` do
  today; publication rows via `PublicationLedger::insert`
  (`persistence.rs:330`). Kill/restart proof extends the
  `live-crash-resume.sh` stop/start seam mid-plan; sequencer re-derivation
  is asserted by invoking the pure function before and after restart with
  no state carried.

## 12. Dependency relocation and lockfile (T2)

- Current state verified: `crates/salsa-cli/Cargo.toml:36-37` —
  `[dev-dependencies]\norchestration = { path = "../orchestration" }`;
  runtime `[dependencies]` (15-34) contain `gh`, `runs`, `approvals`,
  `evidence`, `contracts`, etc., but not `orchestration`.
- **Relocation does not change `Cargo.lock`**: `crates/Cargo.lock` already
  records `orchestration` in the `salsa-cli` package's single combined
  dependency list (lock entry `name = "salsa-cli"` at `Cargo.lock:3066`,
  `"orchestration"` listed at `Cargo.lock:3079`), because Cargo.lock does
  not distinguish dev from runtime dependencies and `orchestration
  0.1.0` is already resolved in the graph (`Cargo.lock:2182-2184`). Moving
  the line between sections with identical spec (`path = 
  "../orchestration"`, no version/feature change) leaves the resolved
  graph byte-identical.
- No new external dependency is required by any T1–T6 change: ingress
  submission uses the already-present `reqwest` (`salsa-cli/
  Cargo.toml:26`); everything else is workspace-internal.

## 13. `.lockedfiles` reconfirmation

Globs at this ref (`.lockedfiles`, 18 lines): `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
`.gitignore`, `AGENTS.md`.

Protected paths relevant to the touch set: `contracts/schemas/*` (evidence
envelope and request envelope shapes — consumed read-only; §4/§9 confirm
no wire change) and `contracts/tests/*` (AJV suite — regression gate
only). **No protected-path change is proposed by any member T1–T6.** The
full touch set (§15) lies in `crates/**` (unlocked),
`docs/tickets/phase-3/README.md` (unlocked; `.lockedfiles` locks only
`docs/tickets/phase-1/*`), and `docs/reports/phase-3/*` (the
builder-writable report path).

## 14. Frozen-contract / migration / dependency verification

Verified at this ref — **no frozen contract conflict**:

- No migration: every table needed exists —
  `approvals` (`approvals/migrations/0001_approvals.sql`),
  `evidence_records`/`chain_head`
  (`evidence/migrations/0001_evidence_store.sql`: insert-only chain with
  singleton locked cursor), `intake_records` (+`0002_declared_ticket_path`),
  `execution_operations`/`execution_claims`
  (`orchestration/migrations/0001_execution_state.sql`),
  `publication_records` (`gh/migrations/0002_publication_target.sql`),
  attribution/spend (`model-gateway/migrations/*`). Full inventory
  re-listed from `crates/*/migrations/` at this ref.
- No schema change: `contracts/schemas/` contains the five frozen schemas
  (evidence v0/v1/v2, request v0, stage-contract v0); nothing in T1–T6
  alters an envelope, approval, consumption, or publication wire shape
  (§4, §5, §7, §8).
- No stage-contract change: `contracts/stages/` (11 contracts) is
  untouched; no new workflow type or stage is introduced (plan Execution
  rules; dispatch reuses `ExecutionWorkflow`).
- No new dependency and no lockfile update (§12).

No blocking escalation is required.

## 15. Final minimal touch set, import plan, test matrix (T1–T5)

| Member | Files touched | New imports (all workspace-existing) |
|---|---|---|
| T1 sequencer + gate grammar | new `crates/orchestration/src/execution/closure.rs` (name illustrative) exported from `execution/mod.rs`; gate parse fns in `execution/tickets.rs` | none beyond crate-internal (`tickets`, `contracts`, `uuid`) |
| T2 execute verb | `crates/salsa-cli/src/main.rs` (Command variant + arm), new `crates/salsa-cli/src/execute.rs`; `crates/salsa-cli/Cargo.toml` (relocate `orchestration` dev→runtime, §12) | `orchestration::execution::{ExecutionRequest, closure::*}`, `approvals::Approvals::for_request/get`, `evidence::EvidenceStore`, `gh::persistence::PublicationLedger`, `reqwest` (present) |
| T3 gate-GO approve subcommand | `crates/salsa-cli/src/main.rs` (`ApproveCommand` variant + command fn; possibly a new `approve_gate.rs`) | `orchestration::consumption::consume_verified`, `approvals`, `artifact_store::ArtifactStore`, `evidence` |
| T4 runs/dashboard projection | `crates/runs/src/lib.rs` (SubStatus variants + labels + classification inputs), `crates/salsa-cli/src/runs.rs`, `crates/dashboard/src/lib.rs` (+`present.rs` only if styled) | none new |
| T5 harness | `crates/orchestration/tests/*` (+ new integration test file), possibly `crates/orchestration/scripts/` extension | test-only, existing patterns |
| T6 docs | `docs/tickets/phase-3/README.md`, exit note in `docs/reports/phase-3/` | n/a |

Test matrix (binding for T1–T5; every row names its anchor):

| Area | Tests | Anchor/pattern |
|---|---|---|
| Gate grammar | declared/absent/duplicate/empty/malformed/preamble-only; fail-closed errors | beside `tickets.rs:136-220` tests |
| Sequencer derivations | all-complete; first/subsequent eligible; accepted-unpublished parks; wrong-request-id and wrong-digest publication refuse; escalation parks; consumed-no-terminal in-doubt; gate parks despite publication; reserved-unconsumed gate does not resume; consumed-without-narration does not resume; consumed+narrated resumes only with publication; duplicate lineage refuses | new unit tests over synthetic durable facts (plan T1 §4) |
| Execute verb | parsing/no-override enforcement; exact-one approval selection; zero/multi/mismatch refusal; request construction; reconciliation (consumed/no-terminal; reserved/untouched) | CLI test pattern `salsa-cli/src/runs.rs:481+`; approvals CAS tests in `approvals` crate |
| Gate-GO | deterministic key construction; dispatch↔gate non-substitution (DigestMismatch); same-key idempotent reconcile; different-key no replay | `approvals/src/lib.rs` CAS tests; `orchestration/tests/consumption.rs` |
| Runs/dashboard | classification rows for new labels; serde round-trip incl. `EscalationGate` fallback; CLI line render; dashboard badge; alerter compile/tests | `runs/src/lib.rs:1671,1690` pattern; `salsa-cli/src/runs.rs:481+`; `dashboard/src/lib.rs:1075`; `alerter/src/checks/queue.rs:115+` |
| Restart proof | kill/restart mid-plan: no re-dispatch of accepted member, no skip of unaccepted; publication exact-match barrier; gate withheld/reserved blocks; escalated blocks; in-doubt visible | `orchestration/tests/live_restate.rs` + `scripts/live-crash-resume.sh` stop/start seam; DB-backed suites `execution_state.rs`/`consumption.rs` |
| Full gates | `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` from `crates/`; AJV suite from `contracts/tests` | DoD |

## 16. UI/UX output contracts (for T2–T4 implementation)

- Execute success line carries: execution request id, member id/index,
  plan digest, selected approval id (plan T2 §3); refusals name the
  disposition (no/ambiguous approval, publication parked, gate parked,
  escalated, in-doubt, invalid lineage, ingress failure) in the existing
  `<verb> failed for <id>: <reason>` stderr convention (§2).
- Gate-GO output carries: approval id, gate, member index, bound digest,
  deterministic consumer key, narration seq (plan T3 §3).
- Runs: parked runs distinguishable in `salsa runs` plain/JSON lines
  (`salsa-cli/src/runs.rs:55-72`) and dashboard badges
  (`dashboard/src/lib.rs:289-308`); consumer keys remain the member
  binding in `runs show` timelines (`runs/src/lib.rs:1074`).
- Component-diagram wording correction (plan §3 UI/UX): the accepted
  discovery's flow map (§4) already places `consume_verified` inside
  admission; this addendum restates normatively: **approval consumption
  belongs to execution admission
  (`admission.rs:281` → `consumption.rs:99`), never to the dispatch CLI.**
  The existing report is locked against edits for this member, so the
  correction lives here.

## 17. Residual risks restated (binding context from ticket §6 Amendment)

- Concurrent-dispatch race: two simultaneous operator invocations may
  double-dispatch one member under two fresh approvals; bounded,
  lineage-visible (two consumer keys on the planning chain), accepted
  under the single-operator CLI posture. Detection derives from the same
  sequencer derivation (duplicate-lineage refusal row in the T1 matrix).
- Synchronous ingress calls are rejected in favor of `/send` + watch
  (§3 timeout facts); uncertain submissions reconcile, never re-mint.

## Verdict

**GO.**

Every interface T1–T6 needs exists at this ref, verified by direct source
inspection with `file:line` citations: direct `ExecutionWorkflow` Restate
ingress with key-checked deterministic identity (§3), reserved-approval
lookup via existing `Approvals::for_request` with no additive API (§4),
admission-owned consumption and planning-chain narration (§4), arbitrary
gate strings confirmed end-to-end for digest-bound gate-GO approvals (§5),
a fail-closed `Gate:` grammar seam in unlocked `tickets.rs` (§6), a
cycle-free pure-sequencer input boundary for publication facts (§7), an
additive forward-tolerant runs status extension with the complete consumer
set including the newly-found alerter crate (§8), an existing restart
harness with a deterministic fixture path (§11), and a lock-stable
dependency relocation (§12). No migration, schema change, stage-contract
change, new dependency, lockfile update, or locked-path modification is
necessary (§13, §14). No frozen contract conflict exists.
