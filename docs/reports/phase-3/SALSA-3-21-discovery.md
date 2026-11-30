# SALSA-3-21-01 — Read-only discovery: persist the declared ticket path at intake admission

Verified facts for the SALSA-3-21 implementation plan, with `file:line`
citations against this worktree (branch `build/salsa-3-21`, pinned ref
`65ee747b2281e641fc718b61a6ae74f552286483`). No source, test, contract,
schema, workflow, lockfile, migration, registry, manifest, or dependency
file was modified during discovery; the live factory database was never
touched. Every claim below was read from the cited file at the pinned
ref, not inferred from naming.

---

## 1. The complete `IntakeState::submit` admission flow

Entry point: `async fn submit(&self, value: Value) ->
Result<SubmissionResponse, ApiError>` — `crates/intake/src/lib.rs:321`,
reached from the HTTP handler `submit_request`
(`crates/intake/src/lib.rs:614-623`, routed at
`crates/intake/src/lib.rs:558-564`, bearer-authenticated by middleware
at `crates/intake/src/lib.rs:586-595`).

Ordered branches inside `submit`, each a refusal exit unless noted:

1. **Schema validation** — `iter_errors` against the embedded frozen
   request schema (`crates/intake/src/lib.rs:322-330`; schema embedded
   at `crates/intake/src/lib.rs:36-37` from
   `contracts/schemas/request-envelope.v0.schema.json`). Failure ⇒
   `ApiError::InvalidSchema` (HTTP 422, `crates/intake/src/lib.rs:141-145`).
2. **Envelope parse** — `serde_json::from_value::<RequestEnvelope>`
   (`crates/intake/src/lib.rs:332-333`). Failure ⇒
   `ApiError::InvalidEnvelope`.
3. **Payload identity** — `ticket_digest(&request)` computed before any
   tier/plane override (`crates/intake/src/lib.rs:337`; function at
   `crates/intake/src/lib.rs:1015-1019`).
4. **Durable idempotency gate** — `self.0.store.find_record(&id)`
   (`crates/intake/src/lib.rs:342`); an existing record diverts to
   `resolve_resubmission` (`crates/intake/src/lib.rs:344`, function at
   `crates/intake/src/lib.rs:419-453`) **before** pinning, lint, or any
   insert (proven by test `admitted_duplicates_are_resolved_before_pinning_and_linting`,
   `crates/intake/src/lib.rs:1906`).
5. **Policy classification** — `classify_request(request.request_type,
   &request.targets, &self.0.locked_globs)`
   (`crates/intake/src/lib.rs:348-349`, function at
   `crates/intake/src/lib.rs:690-722`); tier override
   (`crates/intake/src/lib.rs:351`), plane override
   (`crates/intake/src/lib.rs:355`), policy decision derivation (T3 ⇒
   `HumanApprovalRequired`, else `AutoProceed`,
   `crates/intake/src/lib.rs:357-361`). **Verified nuance:** there is
   no policy-*denial* refusal branch in `submit`; policy evaluation
   yields a decision value recorded in the row, and the only
   policy-shaped refusals are the fail-closed classification outcomes
   feeding T3. All genuine refusal exits (steps 1, 2, 6, 7, and the
   store-write failure in step 8) occur strictly before a durable row
   exists.
6. **Target pinning** — `pin_targets(&request.targets, ...)` resolves
   every target to `"repo@sha"` or refuses
   (`crates/intake/src/lib.rs:362`; function at
   `crates/intake/src/lib.rs:851-893`).
7. **SALSA-3-11 ticket lint seam (plan-only)** —
   `if matches!(request.request_type, RequestType::Plan) {
   lint_plan_ticket(...)? }` (`crates/intake/src/lib.rs:367-369`;
   gating comment at `crates/intake/src/lib.rs:363-366`: "before the
   durable record and everything downstream of it"). See §2.
8. **First-writer-wins INSERT** — `IntakeRecord` construction
   (`crates/intake/src/lib.rs:370-379`) then
   `self.0.store.insert_record(&record)`
   (`crates/intake/src/lib.rs:380-387`); a write failure refuses the
   request with no dispatch (comment at
   `crates/intake/src/lib.rs:380-382`; proven by
   `record_write_failure_refuses_admission_without_any_dispatch`,
   `crates/intake/src/lib.rs:1526`).
9. **Authoritative re-read** — `find_record(&id)`
   (`crates/intake/src/lib.rs:391-397`); digest mismatch ⇒
   `duplicate_conflict` (`crates/intake/src/lib.rs:398-400`).
10. **Dispatch** — `initiate_workflow(&id, &request,
    &authoritative.target_refs)` (`crates/intake/src/lib.rs:402-405`;
    function at `crates/intake/src/lib.rs:459-524`), then
    `record_invocation` (`crates/intake/src/lib.rs:406-411`) and the
    response (`crates/intake/src/lib.rs:412`).

**Lint/policy refusals precede any insert:** the lint gate at
`crates/intake/src/lib.rs:367-369` sits textually and control-flow-wise
before the `IntakeRecord` construction at `crates/intake/src/lib.rs:370`
and the insert at `crates/intake/src/lib.rs:385`; the `?` operator exits
`submit` on refusal. Database-gated proof:
`a_lint_refused_plan_leaves_zero_durable_residue_and_dispatches_nothing`
(`crates/intake/tests/lint_refusal_postgres.rs:232`) asserts zero rows
in `intake_records`, `intake_dispatches`, `model_gateway_attribution`,
`evidence_records`, and `model_gateway_daily_spend`, and zero ingress
deliveries, after a lint-refused plan.

## 2. The SALSA-3-11 lint seam and the canonical resolved ticket path

- Function: `fn lint_plan_ticket(targets: &[RequestTarget], target_refs:
  &[String], repositories: &HashMap<String, PathBuf>) -> Result<(),
  ApiError>` — `crates/intake/src/lib.rs:901-905`; normative comment at
  `crates/intake/src/lib.rs:895-900` ("the ticket is the first declared
  path of the first target … the producer's and workflow's shared
  convention").
- **`targets[0]` selection:** `targets.first()` with
  `TicketUnreadable("plan request declares no targets")` on absence —
  `crates/intake/src/lib.rs:906-908`.
- **`paths[0]` selection and the canonical value:** `let ticket_path =
  target.paths.as_ref().and_then(|paths| paths.first())` with
  `TicketUnreadable("plan request declares no ticket path
  (targets[0].paths[0])")` on absence —
  `crates/intake/src/lib.rs:909-917`. Type: `&String` **borrowed** from
  `request.targets[0].paths` (`RequestTarget.paths: Option<Vec<String>>`,
  `crates/contracts/src/lib.rs:121-130`). It is not `Option` at the
  point of use (the `ok_or_else` has already refused); it is cloned
  today only into the lint-refusal error (`ticket_path.clone()`,
  `crates/intake/src/lib.rs:935-938`). No normalization or
  transformation is applied — the persisted value would be the verbatim
  requester-declared string that the lint proved readable as a blob at
  the pinned commit (`read_pinned_ticket`,
  `crates/intake/src/lib.rs:948-985`).
- **Plan-only scope:** the seam is reached only under
  `matches!(request.request_type, RequestType::Plan)`
  (`crates/intake/src/lib.rs:367`). `RequestType` discriminator:
  `string_enum!(RequestType { Plan => "plan", Implement => "implement",
  Review => "review", Fix => "fix", Investigate => "investigate",
  Maintenance => "maintenance" })` — `crates/contracts/src/lib.rs:41-48`;
  envelope field `request_type` at `crates/contracts/src/lib.rs:85-86`.
- **Carrying the value to the write:** `lint_plan_ticket` is `submit`'s
  private sibling in the same module — no imports or visibility changes
  are needed. The minimal source-supported mechanism is changing its
  return type to `Result<String, ApiError>` (returning
  `ticket_path.clone()` on success), captured at the single call site
  `crates/intake/src/lib.rs:367-369` into an `Option<String>` that is
  `None` for non-plan requests, then moved into the `IntakeRecord` at
  `crates/intake/src/lib.rs:370-379`. The only other reference to the
  path value is the error arm (`crates/intake/src/lib.rs:935-938`),
  unaffected.

## 3. The admission DTO, write signature, SQL, and consumers

- **DTO:** `pub struct IntakeRecord` — `crates/intake/src/store.rs:21-35`
  (fields `request_id: String`, `ticket_digest: String`,
  `requester_principal: String`, `submitted_at: DateTime<Utc>`,
  `risk_tier: RiskTier`, `target_refs: Vec<String>`, `policy_rule:
  String`, `policy_decision: PolicyDecisionValue`). Re-exported from the
  crate root at `crates/intake/src/lib.rs:35`.
- **Write signature:** `pub async fn insert_record(&self, record:
  &IntakeRecord) -> Result<(), StoreError>` —
  `crates/intake/src/store.rs:118`. Callers (grep-complete): `submit` at
  `crates/intake/src/lib.rs:383-387`, and tests
  `crates/intake/tests/postgres.rs:117,153,162,201,225` and
  `crates/intake/src/lib.rs` unit tests via the HTTP surface. No caller
  exists outside `crates/intake` (workspace grep for `IntakeRecord` /
  `IntakeStore` / `find_record` matches only `crates/intake/**` and the
  registry file `crates/salsa-cli/src/migrate.rs` for the migration SQL).
- **SQL and bind order** (`crates/intake/src/store.rs:135-152`):
  `INSERT INTO intake_records (request_id, ticket_digest,
  requester_principal, submitted_at, risk_tier, target_refs,
  policy_rule, policy_decision, disposition) VALUES ($1::uuid, $2, $3,
  to_timestamp($4::bigint / 1000000.0), $5, $6::jsonb, $7, $8,
  'admitted') ON CONFLICT (request_id) DO NOTHING`, bound in order:
  `request_id`, `ticket_digest`, `requester_principal`,
  `submitted_at.timestamp_micros()`, `risk_tier.as_str()`, `target_refs`
  (JSON text), `policy_rule`, `policy_decision.as_str()`. `disposition`
  is a SQL literal, not a bind.
- **Conflict target / idempotency:** `ON CONFLICT (request_id) DO
  NOTHING` (`crates/intake/src/store.rs:141`) — first writer wins;
  the duplicate's content is discarded and the authoritative re-read at
  `crates/intake/src/lib.rs:391-397` arbitrates (digest mismatch ⇒ HTTP
  409 via `duplicate_conflict`, `crates/intake/src/lib.rs:1025-1030`).
  Proven by `duplicate_writes_are_first_writer_wins_and_never_mutate_history`
  (`crates/intake/tests/postgres.rs:149`).
- **Read path:** `find_record` selects `RECORD_COLUMNS`
  (`crates/intake/src/store.rs:89-93`, used at
  `crates/intake/src/store.rs:96-115`), decoded by `record_from_row`
  (`crates/intake/src/store.rs:214-240`). `disposition` is not selected;
  an added column must be appended to `RECORD_COLUMNS`,
  `record_from_row`, and the struct together.
- **FK behavior:** `intake_dispatches.request_id UUID PRIMARY KEY
  REFERENCES intake_records (request_id)`
  (`crates/intake/migrations/0001_intake_records.sql:43-46`); orphan
  dispatches are schema-refused (test at
  `crates/intake/tests/postgres.rs:181`).
- **Consumers of the write result:** `insert_record` returns `Ok(())`;
  the value consumed downstream is the **re-read** `authoritative:
  IntakeRecord` (`crates/intake/src/lib.rs:391-397`), feeding the digest
  check (`:398`), dispatch pins (`:404`), and `submission_response`
  (`crates/intake/src/lib.rs:412`, function at `:1002-1010` — exposes
  `request_id`, `risk_tier`, `target_refs`, `invocation_id` only, so an
  added column does not leak to the HTTP surface). The status endpoint
  `get` also consumes records (`crates/intake/src/lib.rs:526-541`) and
  likewise exposes no new field.
- **Persist-before-dispatch:** the insert (`:380-387`) precedes
  `initiate_workflow` (`:402-405`); comment at
  `crates/intake/src/lib.rs:380-382` ("durable BEFORE any dispatch").
  Regression tests: `record_write_failure_refuses_admission_without_any_dispatch`
  (`crates/intake/src/lib.rs:1526`) and
  `unreachable_ingress_fails_closed_leaving_a_recoverable_record`
  (`crates/intake/src/lib.rs:1472`); recovery of the
  admitted-but-undispatched window in `resolve_resubmission`
  (`crates/intake/src/lib.rs:436-452`, test at `:1581`).

## 4. Non-plan requests and SQL NULL

Non-plan requests take the identical `submit` path but skip the lint
gate entirely (`matches!` guard, `crates/intake/src/lib.rs:367`), so no
ticket path is ever resolved for them — proven by
`implement_requests_are_not_linted_but_plans_are`
(`crates/intake/src/lib.rs:1879`), which admits an `implement` envelope
whose lone declared path is not a ticket.

Minimal NULL mechanism, fully source-supported: a new
`declared_ticket_path: Option<String>` field on `IntakeRecord`
(`crates/intake/src/store.rs:21-35`), populated `Some(path)` only inside
the existing plan-only branch and `None` otherwise, bound as a ninth
parameter in the single INSERT. sqlx already binds `Option<T>` as SQL
NULL — precedent in this workspace: `find_invocation` round-trips
`Option<String>` through `fetch_optional`
(`crates/intake/src/store.rs:159-176`), and nullable text columns with
`Option` bindings are established in
`crates/gh/migrations/0002_publication_target.sql:19-23` (columns made
nullable) with their Rust writers. Non-plan semantics are untouched: the
guard at `:367` is unchanged, no new branch executes for them, and the
`MemoryStore` variant stores the whole record without schema
(`crates/intake/src/store.rs:57-80`).

## 5. Migration mechanics

- **Conventions:** per-crate `migrations/NNNN_name.sql`
  (`crates/intake/migrations/0001_intake_records.sql`); ALTER-only
  additive migrations are established precedent —
  `crates/gh/migrations/0002_publication_target.sql` and
  `crates/artifact-store/migrations/0002_operator_provenance.sql`. The
  new file would be `crates/intake/migrations/0002_declared_ticket_path.sql`.
- **Registration is explicit and mandatory.** Migrations are
  **embedded**, not file-discovered at runtime: `const REGISTRY:
  &[EmbeddedMigration]` with `include_str!` entries —
  `crates/salsa-cli/src/migrate.rs:12-53`; `intake/0001_intake_records.sql`
  is the last entry (`crates/salsa-cli/src/migrate.rs:49-52`).
  `migrate_connection` applies REGISTRY entries in listed order,
  skipping recorded identities and hashing content against
  `factory_schema_migrations` for drift
  (`crates/salsa-cli/src/migrate.rs:286-376`). The unit test
  `registry_contains_every_workspace_migration`
  (`crates/salsa-cli/src/migrate.rs:439`) enumerates every
  `crates/*/migrations/*.sql` on disk and asserts registry equality —
  so adding the file **without** a REGISTRY entry fails `cargo test
  --workspace`. Both the file and the registry entry are required.
- **`salsa migrate` route:** CLI subcommand `Migrate { baseline }`
  (`crates/salsa-cli/src/main.rs:122-126`) → `migrate_command`
  (`crates/salsa-cli/src/main.rs:378`, function at `:430-454`) →
  `migrate::migrate(database_url, baseline, applied_by)`
  (`crates/salsa-cli/src/migrate.rs:145-157`), connecting via
  `FACTORY_MIGRATE_DATABASE_URL` (`crates/salsa-cli/src/main.rs:62`)
  under advisory lock `9_002_003` (`crates/salsa-cli/src/migrate.rs:4,
  160-178`).
- **SALSA-3-13 ownership preflight:** `assert_managed_table_ownership`
  runs before any DDL on the same connection
  (`crates/salsa-cli/src/migrate.rs:250-285`, invoked at `:291`), using
  `OWNERSHIP_PREFLIGHT_QUERY` (`:236-244`) over tables derived by
  `created_tables` (`:183-214`). An ALTER-only migration **creates no
  table**, so it adds nothing to the managed set — exactly like
  `gh/0002` and `artifact-store/0002`, asserted empty in
  `created_tables_derives_managed_set_from_registry_sql`
  (`crates/salsa-cli/src/migrate.rs:483,500-503`). The preflight still
  protects `intake_records` itself via the `intake/0001` entry.
- **Grants:** `0001` grants are table-level — `GRANT SELECT, INSERT ON
  intake_records, intake_dispatches TO factory_writer`
  (`crates/intake/migrations/0001_intake_records.sql:55-58`).
  PostgreSQL table-level privileges apply to all columns, including
  columns added later, so **an additive nullable column requires no
  grant statement**; precedent: `gh/0002_publication_target.sql` adds a
  column with no GRANT/REVOKE. No registry change beyond the new
  `EmbeddedMigration` entry is required; no CLI command change is
  required.

## 6. Test harnesses and extension points

All database-gated tests follow the disposable scratch-database
convention (E3-06/E3-07): `SALSA_TEST_ADMIN_DATABASE_URL`,
`SALSA_TEST_MIGRATE_DATABASE_URL`, `SALSA_TEST_WRITER_DATABASE_URL`,
`#[ignore]`d, never a database named `factory`.

- **Store-level harness:** `crates/intake/tests/postgres.rs` —
  `disposable_db` applies `0001` via `include_str!`
  (`crates/intake/tests/postgres.rs:36-82`, migration applied at
  `:63-66`); record fixture `admission_record`
  (`crates/intake/tests/postgres.rs:96-109`, must gain the new field).
  Existing coverage:
  - successful admission persistence + restart durability —
    `admission_records_round_trip_and_survive_a_store_restart`
    (`crates/intake/tests/postgres.rs:112`);
  - duplicate/idempotent submission —
    `duplicate_writes_are_first_writer_wins_and_never_mutate_history`
    (`:149`);
  - schema constraints/FK — `schema_refuses_orphan_dispatches_and_malformed_records`
    (`:181`, includes a direct old-shape column-list INSERT at
    `:197-208` usable as the historical-row pattern);
  - append-only grants — `the_writer_role_cannot_update_or_delete_admission_history`
    (`:220`).
- **Full-stack refusal harness:** `crates/intake/tests/lint_refusal_postgres.rs`
  — lint refusal leaves zero durable residue and dispatches nothing
  (`:232`), with a factory-database guard (`:38-66`) and mock Restate
  ingress (`:236-250`).
- **In-process (MemoryStore/Stub) unit tests** in
  `crates/intake/src/lib.rs`: persist-before-dispatch (`:1526`,
  `:1472`), idempotency/conflict (`:1325`, `:1581`, `:1644`, `:1906`),
  lint refusal side-effect-freedom (`:1737`, `:1935`), plan success
  bytes (`:1825`), non-plan flow (`:1879`).
- **Boot regression** (not affected): `crates/intake/tests/boot.rs`.
- **Historical-row NULL proof is implementable in the existing
  harness:** a new `#[ignore]`d test in `crates/intake/tests/postgres.rs`
  can (a) apply only `0001` via `include_str!` on the migrator pool
  (pattern at `:63-66`), (b) insert an old-shape row with the explicit
  pre-3-21 column list (pattern at `:197-208`, via the writer pool),
  (c) apply `0002` via `include_str!` on the migrator pool, and
  (d) assert `declared_ticket_path IS NULL` for the pre-existing row —
  no live migration, no new environment, no new dependency. (The
  `salsa-cli` migrate tests independently exercise full REGISTRY
  sequencing against scratch databases,
  `crates/salsa-cli/src/migrate.rs:379+`, and will pick up `0002`
  automatically once registered.)

## 7. Lock-status audit of every prospective implementation path

`.lockedfiles` globs at the pinned ref (`.lockedfiles:6-19`):
`contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
`docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
`docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
`.github/workflows/*`, `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`,
`.lockedfiles`, `.gitignore`, `AGENTS.md`.

| Prospective path | Lock status |
|---|---|
| `crates/intake/migrations/0002_declared_ticket_path.sql` (new) | not locked |
| `crates/intake/src/lib.rs` | not locked |
| `crates/intake/src/store.rs` | not locked |
| `crates/salsa-cli/src/migrate.rs` (REGISTRY entry) | not locked |
| `crates/intake/tests/postgres.rs` | not locked |
| `docs/reports/phase-3/SALSA-3-21-exit-note.md` (new) | not locked; the authorized builder docs path |
| `contracts/schemas/request-envelope.v0.schema.json` | **LOCKED — not touched**: envelope unchanged, no new request field |
| `contracts/tests/*` | **LOCKED — not touched**: no HTTP/refusal contract change (`SubmissionResponse` at `crates/intake/src/lib.rs:1002-1010` and `RequestStatusResponse` at `:526-541` expose no new field) |
| `crates/*/Cargo.toml`, `crates/Cargo.lock` | not locked; **unchanged** (no new dependency; sqlx `Option` binding is existing capability) |

**Contract-impact conclusion: no frozen or locked contract is affected.**
The change is confined to intake persistence internals, one additive
registered migration, the salsa-cli migration registry, intake tests,
and the phase-3 reports path. No escalation is required.

## 8. UI/UX confirmation

The ticket remains limited to internal persistence: no UI, CLI-output,
dashboard, HTTP request, or HTTP response change is needed or proposed.
The HTTP surface (`SubmissionResponse`, `RequestStatusResponse`,
OpenAPI document at `crates/intake/src/lib.rs:648-667`) is untouched.
SALSA-3-17 through SALSA-3-20 remain deferred consumers of the nullable
column; no read-model, rollup, evidence-envelope, or request-envelope
change is proposed here.

## 9. Inputs for the revised implementation plan

Single builder commit, exact file set:

1. `crates/intake/migrations/0002_declared_ticket_path.sql` — new:
   `ALTER TABLE intake_records ADD COLUMN declared_ticket_path TEXT;`
   (nullable, no default, no backfill, no constraint, no grant — §5).
2. `crates/salsa-cli/src/migrate.rs` — append `EmbeddedMigration {
   identity: "intake/0002_declared_ticket_path.sql", sql:
   include_str!(…) }` after the `intake/0001` entry (`:49-52`).
3. `crates/intake/src/store.rs` — add `declared_ticket_path:
   Option<String>` to `IntakeRecord` (`:21-35`); append the column to
   `RECORD_COLUMNS` (`:89-93`), to the INSERT column list and binds
   (`:135-152`), and to `record_from_row` (`:214-240`).
4. `crates/intake/src/lib.rs` — `lint_plan_ticket` returns
   `Result<String, ApiError>` (clone of the canonical
   `targets[0].paths[0]` value, `:909-917`); capture at the call site
   (`:367-369`) into `Option<String>`; populate the `IntakeRecord`
   (`:370-379`); update in-crate test fixtures as needed.
5. `crates/intake/tests/postgres.rs` — extend `admission_record`
   (`:96-109`) and round-trip assertions; add the plan-path persistence
   assertion and the historical-row NULL test (§6).
6. `docs/reports/phase-3/SALSA-3-21-exit-note.md` — exit evidence,
   including the live `salsa migrate` run through the ownership
   preflight (parent-ticket AC1).

Ordered members: migration file → registry entry → store DTO/SQL →
lint-seam return value and record population → tests → exit note.

Verification commands (from `crates/`): `cargo fmt --check`;
`cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test --workspace`; database-gated proofs via
`cargo test -p intake --test postgres -- --ignored` and
`cargo test -p intake --test lint_refusal_postgres -- --ignored`
(scratch Postgres with `SALSA_TEST_*_DATABASE_URL`); ajv suite from
`contracts/tests` (unchanged, must stay green). Live-database AC1
evidence is an operator-run `salsa migrate`, not a test.

## 10. Discovery validation record

- `git diff -- 'crates/**/Cargo.toml' crates/Cargo.lock` — empty (no
  dependency changes).
- Working-tree diff at commit time contains only this report.
- Locked-file audit: §7; no locked glob matches any prospective path.
- Repository searches performed: workspace-wide greps for
  `IntakeRecord`, `IntakeStore`, `find_record`, `insert_record`,
  `intake_records`, `lint_plan_ticket`, `RequestType`, `REGISTRY`,
  `MIGRATE_DATABASE_URL_ENV`, and `SALSA_TEST` across `crates/`
  (producer, transformer, persistence, migration, and test locations all
  inspected; no consumer of the intake store exists outside
  `crates/intake` and the registry).
- No live migration was run and no live database was touched; the DoD
  commands below validate the unchanged workspace, not unimplemented
  future work.
