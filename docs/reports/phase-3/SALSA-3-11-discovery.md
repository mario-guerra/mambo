# SALSA-3-11-01 — Read-only discovery: fail-closed ticket lint at plan intake

Verified facts for the SALSA-3-11 implementation plan, with `file:line`
citations against this worktree (branch `build/salsa-3-11`, base
`c24d81c`). No source, test, contract, schema, workflow, lockfile,
migration, or dependency file was modified during discovery. Facts that
could not be proven from the repository are labeled **UNRESOLVED**.

## 1. The SALSA-3-10 lint API

### 1.1 Entry point, input type, result type

- Module export: `pub mod ticket_lint;` —
  `crates/contracts/src/lib.rs:9`. The lint lives inside the
  `contracts` crate; there is no separate lint crate.
- Entry point: `pub fn lint_ticket(content: &str) -> Vec<Violation>` —
  `crates/contracts/src/ticket_lint.rs:184` (`#[must_use]` at
  `crates/contracts/src/ticket_lint.rs:183`). Input is the ticket's
  full text as `&str`; "path reading, UTF-8 decoding, and read-failure
  reporting are the caller's job (CLI now, intake in SALSA-3-11 —
  which receives ticket *content*)" —
  `docs/reports/phase-3/SALSA-3-10-design.md:62-66`.
- `lint_ticket` never fails and never panics; malformed input produces
  violations, not errors — `crates/contracts/src/ticket_lint.rs:177-182`.
  Output is sorted by `(line, column, rule id)` and deterministic —
  `crates/contracts/src/ticket_lint.rs:198`.
- Aggregate violation type: `pub struct Violation` —
  `crates/contracts/src/ticket_lint.rs:18-29` — with public structured
  fields `rule: &'static str`, `line: usize`, `column: usize`,
  `message: String`, `remedy: &'static str`. File identity is NOT a
  field; the caller supplies the path label when rendering
  (`crates/salsa-cli/src/ticket.rs:14-19`).
- `Violation` derives `Debug, Clone, PartialEq, Eq` only —
  `crates/contracts/src/ticket_lint.rs:17`. It does **not** derive
  `Serialize`; a refusal payload must map the fields explicitly (e.g.
  via `serde_json::json!`, already an intake dependency —
  `crates/intake/src/lib.rs:27`). There is no canonical serialized
  diagnostic representation in the library; the only canonical
  rendering is the CLI's line format (§6.2).
- Rule table: `pub static RULES: &[Rule]` (TKT001–TKT011) —
  `crates/contracts/src/ticket_lint.rs:90-175`; `pub struct Rule` with
  public `id`, `requirement`, `remedy` —
  `crates/contracts/src/ticket_lint.rs:55-63`.

### 1.2 Importability at intake

- `crates/intake/Cargo.toml:14` already declares
  `contracts = { path = "../contracts" }`; intake imports `contracts`
  types today (`crates/intake/src/lib.rs:21-24`). No manifest change is
  needed to call `contracts::ticket_lint::lint_ticket` in-process.
- The in-process consumer pattern is proven by test
  `direct_library_call_needs_no_process` —
  `crates/salsa-cli/src/ticket.rs:72-81` ("no process spawn, no
  filesystem, exactly how intake will invoke it").

### 1.3 All existing call sites (repository-wide search)

`grep -rn "ticket_lint|lint_ticket" --include=*.rs crates/` finds only:

- `crates/contracts/src/lib.rs:9` (module declaration).
- `crates/salsa-cli/src/ticket.rs:12` (import), `:40` (CLI call),
  `:77` (test call).

No other call site exists; intake does not call the lint today.

## 2. The complete plan request path

### 2.1 Producer: `salsa plan`

- Dispatch: `main()` routes the `plan` subcommand to
  `plan::plan_command` — `crates/salsa-cli/src/main.rs:410`.
- `plan_command` → `run()` — `crates/salsa-cli/src/plan.rs:36-48,51`.
- The CLI constructs a `request-envelope.v0` JSON with
  `"type": "plan"` and `targets[0] = {repo, ref: <HEAD sha>, paths}`
  where `paths[0]` is the ticket's repo-relative path
  (`let mut paths = vec![relative_ticket.clone()];`) —
  `crates/salsa-cli/src/plan.rs:79-102`.
- **The envelope carries only the ticket's path, never its content.**
  The schema has no content field and is closed
  (`"additionalProperties": false` —
  `contracts/schemas/request-envelope.v0.schema.json:7`; `paths` is a
  requester assertion of repo-relative paths —
  `contracts/schemas/request-envelope.v0.schema.json:60-65`).
- Submission: `POST {intake}/requests` with bearer token —
  `crates/salsa-cli/src/plan.rs:232-246`.

### 2.2 Intake admission (`IntakeState::submit`, the seam owner)

`crates/intake/src/lib.rs:290-375`, in order:

1. Envelope JSON-Schema validation; any error returns
   `ApiError::InvalidSchema(errors)` — `crates/intake/src/lib.rs:291-299`
   (schema compiled from the frozen
   `contracts/schemas/request-envelope.v0.schema.json`, embedded at
   `crates/intake/src/lib.rs:36-37`).
2. Typed parse into `RequestEnvelope` — `crates/intake/src/lib.rs:301-302`.
3. Canonical payload digest — `crates/intake/src/lib.rs:306`
   (`ticket_digest` = sha256 over the canonical envelope serialization,
   `crates/intake/src/lib.rs:877-885`; despite its name it digests the
   envelope, not ticket content).
4. Durable duplicate check: an existing record short-circuits into
   `resolve_resubmission` — `crates/intake/src/lib.rs:311-315,381-414`.
5. Risk classification and plane override —
   `crates/intake/src/lib.rs:317-324`.
6. Target pinning: `pin_targets` resolves each `repo@ref` to a 40-hex
   commit via `git -C <local checkout> rev-parse --verify` against
   `local_repositories` — `crates/intake/src/lib.rs:331,809-855`
   (git subprocess at `crates/intake/src/lib.rs:823`). Unresolvable
   targets refuse with `ApiError::UnresolvableTarget` (HTTP 422).
7. Durable admission record built and inserted BEFORE any dispatch —
   `crates/intake/src/lib.rs:332-349`; a write failure refuses with
   HTTP 500 and nothing is dispatched (test
   `record_write_failure_refuses_admission_without_any_dispatch`,
   `crates/intake/src/lib.rs:1331`).
8. Workflow dispatch: durable Restate send
   `POST {ingress}/PlanWorkflow/{request_id}/plan/send` —
   `crates/intake/src/lib.rs:365-367,421-487` (URL built at `:439-441`);
   failure refuses fail-closed with HTTP 502
   (`ApiError::Initiation`, `crates/intake/src/lib.rs:118-120,145-149`).
9. Invocation correlation recorded; HTTP 202 with
   `SubmissionResponse` — `crates/intake/src/lib.rs:368-374,572-580`.

Routes/auth: `router()` at `crates/intake/src/lib.rs:520-527`; bearer
auth middleware at `crates/intake/src/lib.rs:548-556`. Binary entry
point: `crates/intake/src/bin/intake-server.rs:16-32` (one
`SALSA_REPOSITORY_SLUG` → `SALSA_REPOSITORY_PATH` local checkout).

### 2.3 Downstream: where spend, model calls, and stage dispatch become reachable

All strictly after the Restate send (step 8 above):

- `PlanWorkflow::plan` handler — `crates/orchestration/src/lib.rs:144-204`
  — drives `PlanningMachine` stages
  (`crates/orchestration/src/workflow.rs:221,268`).
- Model invocation and spend exist only inside stage execution:
  `landed_gateway_invoker` builds the gateway with the daily spend
  ledger — `crates/orchestration/src/lib.rs:272-321`
  (`Gateway::new(..., PostgresDailySpendLedger)` at `:315-320`).
- Spend reservation: `reserve(charge_usd, daily_ceiling_usd)` before
  each model call — `crates/model-gateway/src/lib.rs:207-232`; refusal
  constant `DAILY_CEILING_DEFECT` —
  `crates/orchestration/src/workflow.rs:159`.
- Attribution rows: `INSERT INTO model_gateway_attribution` —
  `crates/model-gateway/src/attribution.rs:71`.
- Ticket content is first read downstream by the context-snapshot
  stage from the pinned checkout
  (`run_context_snapshot_stage(..., pinned_checkout, ...)` —
  `crates/orchestration/src/lib.rs` via
  `crates/orchestration/src/workflow.rs:703-707`;
  `crates/context-snapshot/src/lib.rs:445`). Nothing between intake and
  that stage validates ticket content.

**Conclusion: no model call, no spend reservation, and no stage
dispatch is reachable until `initiate_workflow`
(`crates/intake/src/lib.rs:365-367`) runs. Refusing before that line
provably bounds all three to zero.**

### 2.4 The earliest fail-closed lint seam

- Ticket content is not in the envelope (§2.1), so the earliest point
  where trusted content is *obtainable* is immediately after
  `pin_targets` resolves `repo@sha`
  (`crates/intake/src/lib.rs:331`): intake holds the same
  `local_repositories` checkout it already shells `git` against
  (`crates/intake/src/lib.rs:823`), and `git show <sha>:<path>` reads
  the committed bytes of the declared ticket path at the pinned commit
  (the commit object is present, else `pin_targets` would already have
  refused).
- **The seam is therefore between `crates/intake/src/lib.rs:331`
  (pins resolved) and `crates/intake/src/lib.rs:332-349` (record
  insert), inside `IntakeState::submit`** — before the durable record,
  before the Restate send, before everything in §2.3.
- Lint applies to `RequestType::Plan` only (`Plan => "plan"` —
  `crates/contracts/src/lib.rs:41-43`; `request_type` field at
  `:86`); the submit path also admits `implement` requests
  (test fixture, `crates/intake/src/lib.rs:933`).
- Which declared path is "the ticket" is a convention, not a schema
  rule: the producer puts it first
  (`crates/salsa-cli/src/plan.rs:79-80`) and the workflow derives the
  parent ticket id from `targets.first()?.paths.first()?`
  (`crates/orchestration/src/workflow.rs:587-600`). The implementation
  plan must state which path(s) it lints and keep the derivation
  consistent with these two call sites.
- Ordering fact the implementation plan must decide on: the durable
  duplicate check (`crates/intake/src/lib.rs:311-315`) runs before
  pinning, so a resubmission of an already-admitted id returns the
  stored correlation without re-linting. Records exist only for
  admitted requests (§4), so any such ticket was admitted under the
  rules in force at admission time; re-linting admitted history is
  explicitly out of scope
  (`docs/tickets/phase-3/SALSA-3-11-intake-ticket-lint-enforcement.md`
  §4, "Retroactive validation of already-admitted requests").

## 3. Current refusal contract (type, transport, exit, persistence)

### 3.1 Refusal type and transport

- Refusals are the code-defined `enum ApiError` —
  `crates/intake/src/lib.rs:113-126` — rendered by
  `impl IntoResponse for ApiError` —
  `crates/intake/src/lib.rs:127-163`:
  - `InvalidSchema(Vec<String>)` → **HTTP 422, body
    `{"errors": [...]}`** (`:129-134`) — the envelope-validation
    refusal class.
  - `InvalidEnvelope` → 500 `{"error": ...}` (`:135-139`);
    `UnresolvableTarget` → 422 `{"error": ...}` (`:140-144`);
    `Initiation` → 502 (`:145-149`); `DuplicateConflict` → 409
    (`:150-152`); `Internal` → 500 (`:153-158`).
- These response shapes live only in intake code (utoipa annotations,
  `crates/intake/src/lib.rs:559-571,582-592`; OpenAPI generator
  `crates/intake/src/lib.rs:619-625`). **They are not governed
  by any file under `contracts/schemas/` or `contracts/tests/`** — the
  only intake-adjacent frozen schema is the request envelope itself,
  which the lint change does not alter.
- Distinguishability today: envelope-schema refusal is the only class
  with an `errors` array; all other refusals use a singular `error`
  string. A new `ApiError` variant carrying the structured violation
  list (distinct body shape and/or a machine-readable kind field) is
  purely additive intake code.

### 3.2 CLI status/exit behavior

- `submit()` treats any non-202 as
  `Err("intake returned HTTP {status}: {body}")`, body verbatim and
  untruncated — `crates/salsa-cli/src/plan.rs:232-246` (check at
  `:241-244`).
- `plan_command` prints `plan failed: {error}` to stderr and returns
  `ExitCode::FAILURE` — `crates/salsa-cli/src/plan.rs:40-47`. So
  today every intake refusal already yields nonzero exit with the full
  JSON body on stderr; the renderer is the `eprintln!` at
  `crates/salsa-cli/src/plan.rs:45`.

### 3.3 Refusal persistence

- Every refusal variant returns before `insert_record`
  (`InvalidSchema` `:298`, parse failure `:301-302`, digest failure
  `:306`, `UnresolvableTarget` `:331`, `DuplicateConflict` `:360-362`)
  or IS the failed insert (`Internal`, `:345-349`). **No refused
  request leaves a durable intake record.**

## 4. SALSA-3-12 merge state and the applicable persistence rule

- **SALSA-3-12 is merged at this base.** `git merge-base
  --is-ancestor d7e7b16524544dfdd742300054965b14879857e9 HEAD`
  succeeds; history shows `aa86e5d` ("mark SALSA-3-12 merged") and
  `d7e7b16` ("flip E3-01 to FIXED (SALSA-3-12 merged)") as ancestors of
  base `c24d81c`; the implementation commit is `1fae244` ("SALSA-3-12:
  Durable intake records (E3-01)"). The store
  (`crates/intake/src/store.rs`) and migration
  (`crates/intake/migrations/0001_intake_records.sql`) exist.
- The SALSA-3-12 rule for refusals: records are written **only for
  admitted requests**; refusal records were explicitly deferred —
  `docs/reports/phase-3/SALSA-3-12-design.md:66-77`. The schema
  enforces it: `disposition TEXT NOT NULL CHECK (disposition =
  'admitted')` — `crates/intake/migrations/0001_intake_records.sql:37`;
  the insert hardcodes `'admitted'` —
  `crates/intake/src/store.rs:135-141` (literal at `:140`).
- **Applicable rule for SALSA-3-11: a lint-refused plan request must
  leave no durable intake record**, i.e. the lint must refuse before
  `insert_record` (`crates/intake/src/lib.rs:345-349`) — which the §2.4
  seam already satisfies.

## 5. CLI decoder/renderer and verified display requirements

### 5.1 Existing renderers

- Plan refusal renderer: `crates/salsa-cli/src/plan.rs:45` (stderr,
  whole body, nonzero exit; §3.2).
- Ticket-lint renderer (the parity reference): `render()` →
  `"{path}:{line}:{column}: {rule}: {message} (fix: {remedy})"` —
  `crates/salsa-cli/src/ticket.rs:14-19`, one stderr line per
  violation, exit nonzero on any violation
  (`crates/salsa-cli/src/ticket.rs:21-49`); dispatched from
  `crates/salsa-cli/src/main.rs:413`. Real-binary behavior covered by
  `crates/salsa-cli/tests/ticket_lint_cli.rs` (every violation
  reported `:81-95`; deterministic bytes `:148-166`; phase-3 corpus
  lints clean `:173-203`).

### 5.2 Display requirements the implementation plan must satisfy (verified against §1/§3)

1. Nonzero `salsa plan` exit for lint refusal — already guaranteed by
   `crates/salsa-cli/src/plan.rs:40-47` for any non-202 response.
2. Complete violation list — the refusal body must carry every
   `Violation` (the CLI prints the body whole; nothing in
   `crates/salsa-cli/src/plan.rs:232-246` truncates).
3. Per-violation file, location (line/column), rule, and remedy — all
   available as structured `Violation` fields
   (`crates/contracts/src/ticket_lint.rs:18-29`); the file label must
   be supplied by intake (the declared ticket path), exactly as the
   CLI supplies it (`crates/salsa-cli/src/ticket.rs:40-42`). There is
   no library-canonical serialized form that must be preserved
   byte-for-byte (§1.1).
4. Distinguishable classification — envelope-validation refusals are
   the 422 `{"errors": [...]}` shape (`crates/intake/src/lib.rs:129-134`);
   the lint refusal needs a shape or marker distinct from it and from
   the singular-`error` classes (§3.1). This is achievable entirely in
   intake code.

## 6. Confirmed consumers of plan-intake refusal diagnostics

Repository-wide search for `POST /requests` / intake-URL consumers:

1. `salsa plan` — `crates/salsa-cli/src/plan.rs:232-246` (the only
   machine decoder; treats non-202 bodies as opaque text today).
2. Intake's own unit tests — e.g. `crates/intake/src/lib.rs:1130`
   (asserts the 422 `errors` array), `:1277`, `:1331`, `:1386`.
3. The OpenAPI document generated from the utoipa annotations —
   `crates/intake/src/lib.rs:559-571,619-625` (documents 401/409/422/
   500/502; a new refusal class belongs in these annotations).
4. Human operators via `infra/compose/README.md:43` (documents the
   loopback intake endpoint).

No other HTTP caller of `/requests` exists in the repository.

## 7. Accepted-path parity and side-effect observables (test seams)

- **Accepted-path fixture:** `valid_request()` —
  `crates/intake/src/lib.rs:928-948` — against a real temp git repo
  from `fixture_repository()` (`:950-990`), state assembled by
  `state_with_parts` (`:1015-1028`) with `MemoryStore`
  (`crates/intake/src/store.rs:57-79`) and either
  `WorkflowInitiator::Stub` or a mock Restate ingress.
- **Response-byte comparison mechanism:** the duplicate-submission
  assertion `assert_eq!(duplicate.body, accepted.body)` —
  `crates/intake/src/lib.rs:1179` — plus the full-field
  assertions at `:1150-1175`. For dispatched bytes, the mock-ingress
  sink captures the exact `(workflow key, send body)` —
  `crates/intake/src/lib.rs:1197-1215,1248-1270` — giving
  byte-level accepted-path parity for both the HTTP response and the
  dispatched workflow request.
- **Side-effect observables for "zero spend / zero model / zero
  dispatch" on lint refusal:**
  - No dispatch: mock-ingress sink remains empty; no invocation row
    (`IntakeStore::find_invocation`, `crates/intake/src/store.rs:159-175`).
    Precedent test: `record_write_failure_refuses_admission_without_any_dispatch`
    — `crates/intake/src/lib.rs:1331`.
  - No record: `IntakeStore::find_record` returns `None`
    (`crates/intake/src/store.rs:96-114`) — the §4 persistence rule.
  - No model call / no spend: unreachable without a dispatch (§2.3);
    deterministic downstream observables, if an integration test wants
    belt-and-braces proof, are the stage effect log
    `SALSA_PLANNING_EFFECT_LOG`
    (`crates/orchestration/src/lib.rs:259-271`), the
    `model_gateway_attribution` table
    (`crates/model-gateway/src/attribution.rs:71`, queried by
    `crates/salsa-cli/src/plan.rs:283-289`), and the daily-spend
    ledger reservation path (`crates/model-gateway/src/lib.rs:207-232`).
- **Unit seam:** lint invocation + violation→payload mapping as pure
  functions in `crates/intake/src/lib.rs` (the `lint_ticket` call
  itself is pure, §1.1).
- **CLI/E2E seam:** real-binary test alongside
  `crates/salsa-cli/tests/ticket_lint_cli.rs` asserting nonzero exit
  and all violations with file/location/rule/remedy; parity reference
  is `render()` (`crates/salsa-cli/src/ticket.rs:14-19`).

## 8. Locked-file audit

`.lockedfiles` globs (`.lockedfiles:1-19`): `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
`.gitignore`, `AGENTS.md`.

- This report's path `docs/reports/phase-3/SALSA-3-11-discovery.md`
  matches no glob and follows the existing report convention
  (`docs/reports/phase-3/SALSA-3-03-discovery.md`,
  `SALSA-3-12-discovery.md`, etc.).
- The intended implementation touches only
  `crates/intake/src/lib.rs` (seam + refusal variant + tests),
  possibly `crates/salsa-cli` (rendering/tests), and new test code —
  none matches any locked glob. **No locked file is required for the
  intended change.**

## 9. Frozen-contract feasibility — no T3 escalation required

Distinguishable, complete diagnostics fit the existing refusal
contract without touching `contracts/schemas/*` or `contracts/tests/*`:

- The refusal travels in the intake HTTP response body, whose shape is
  defined in intake code only (§3.1); no frozen schema constrains it.
- The request envelope needs no new field: intake reads ticket content
  itself from the pinned commit in its local checkout (§2.4), so the
  frozen `request-envelope.v0.schema.json` (closed with
  `additionalProperties: false`,
  `contracts/schemas/request-envelope.v0.schema.json:7`) is untouched.
- All violation data is available structurally (§1.1); no lossy
  fallback and no parallel unversioned error shape is needed — the new
  refusal class is one additive `ApiError` variant with its own
  documented body shape, distinguishable from `{"errors": [...]}`.
- No new dependency is required: `contracts` is already a dependency
  of intake (`crates/intake/Cargo.toml:14`) and `serde_json` is
  already in use (`crates/intake/src/lib.rs:27`).

## 10. End-to-end path (verified source facts)

```
salsa plan <ticket.md>                             crates/salsa-cli/src/plan.rs:36-48
  └─ builds request-envelope.v0 (type=plan,
     targets[0].paths[0] = ticket PATH, no content) plan.rs:79-102
  └─ POST {intake}/requests (bearer)               plan.rs:232-246
        │
        ▼
intake IntakeState::submit                         crates/intake/src/lib.rs:290-375
  1 schema validation      ── fail → 422 {"errors":[...]}      lib.rs:291-299
  2 typed parse            ── fail → 500                       lib.rs:301-302
  3 envelope digest                                            lib.rs:306
  4 durable duplicate check ── known id → stored correlation   lib.rs:311-315
  5 classify + plane override                                  lib.rs:317-324
  6 pin targets (git rev-parse) ── fail → 422                  lib.rs:331,809-855
  ╔══ SALSA-3-11 SEAM: read ticket at <sha>:<path>; lint_ticket();
  ║   refuse fail-closed with all violations (no record,
  ║   no dispatch, no spend, no model call)        between lib.rs:331 and 332
  ╚══
  7 insert durable record  ── fail → 500, no dispatch          lib.rs:332-349
  8 Restate send PlanWorkflow/{id}/plan/send ── fail → 502     lib.rs:365-367,421-487
  9 record invocation; 202 SubmissionResponse                  lib.rs:368-374
        │
        ▼
PlanWorkflow::plan → PlanningMachine stages        crates/orchestration/src/lib.rs:144-204
  └─ gateway: daily-spend reserve + model calls    orchestration/src/lib.rs:272-321
                                                   model-gateway/src/lib.rs:207-232
        │
        ▼
salsa plan renders refusal/outcome                 plan.rs:40-47 (nonzero on refusal)
```

## 11. Unresolved facts

- **UNRESOLVED (deployment, not source):** whether the production
  intake container's `SALSA_REPOSITORY_PATH` checkout is fetched
  frequently enough that operator-pinned commits are always present.
  Source guarantees only this much: if `pin_targets` resolves the
  commit, `git show <sha>:<path>` on the same checkout can read the
  committed bytes. A commit absent from the checkout already refuses
  today (`crates/intake/src/lib.rs:835-840`), so the lint seam adds no
  new availability assumption.
- **UNRESOLVED (convention, not contract):** "the ticket is
  `targets[0].paths[0]`" is producer/workflow convention
  (`crates/salsa-cli/src/plan.rs:79-80`,
  `crates/orchestration/src/workflow.rs:587-600`), not schema-enforced.
  The implementation plan must pin this choice explicitly.

## 12. Verdict

Discovery is complete. The non-contract-changing implementation path
exists (§9): enforce `lint_ticket` inside `IntakeState::submit`
between target pinning and record insertion, refuse with a new
additive `ApiError` variant carrying every violation's
file/line/column/rule/message/remedy, leave no intake record, and let
the existing `salsa plan` non-202 handling provide nonzero exit. No T3
escalation is required. Submitted for principal-architect review via
the merge review of this commit (SALSA-3-08 precedent).
