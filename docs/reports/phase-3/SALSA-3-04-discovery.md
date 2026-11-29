# SALSA-3-04 spend-ceiling discovery (SALSA-3-04-01)

**Disposition: IMPLEMENTATION READY.** The factory-wide UTC daily spend
ceiling is implementable entirely through unlocked files, existing workspace
dependencies, and existing evidence/telemetry conventions, without touching
`contracts/*`. This is discovery only: no runtime, schema, migration,
configuration, or infrastructure behavior was changed. Models are referred to
by role only; no provider model-name literal appears in this report.

Inspected immutable repository ref: `c53ac393057fac094ce2d85753d88cffbb61f43a`.

## 1. Read matrix

Every cited line below was read directly at the ref above. Lock
classification is against `.lockedfiles` at the same ref.

| Source | Purpose | Cited lines | Symbol / interface | Implementation impact | Lock class |
|---|---|---|---|---|---|
| `docs/tickets/phase-3/SALSA-3-04-daily-spend-ceiling.md` | Authoritative ticket | 1-80 (headings 17, 29, 53, 72, 78) | acceptance criteria, out-of-scope, permitted deps | Defines scope; no new dependencies permitted beyond workspace | locked (ticket; read-only) |
| `docs/tickets/phase-3/README.md` | Rules of engagement | whole file | DoD, escalation, commit rules | Process constraints | locked (read-only) |
| `.lockedfiles` | Lock inventory | whole file | glob list | Classifies affected files | locked (read-only) |
| `config/routing.v2.toml` | Ceiling config home | 5, 10 | `safety_factor`, `[request_budget_defaults]` | New `[daily_ceiling]`/key rides the same validated table | **unlocked** |
| `crates/model-gateway/src/routing.rs` | Config root type/parser | 8, 22, 32, 39, 72, 104, 121, 179, 242 | `RoutingTable`, `Route`, `PriceCard`, `RoutingError`, `load`, `FromStr`, `validate_route` | Ceiling field parsed+validated here; invalid config fails construction | **unlocked** |
| `crates/model-gateway/src/budget.rs` | Admission mechanism | 6-10, 13-22, 42-66, 75-105, 107-109, 111-113, 120-125 | `StageBudget`, `BudgetStop` (8 variants), `BudgetSession::admit`, `check_call`, `record_attributed_spend`, `remaining_usd` | New ceiling check joins mechanism-1 admission; new `BudgetStop` variant | **unlocked** |
| `crates/model-gateway/src/lib.rs` | Gateway, sessions, cost | 42-45, 47-59, 61-63, 127-134, 164-170, 172-185, 186-207, 209-219, 262, 327, 356-414, 416-487, 489-545, 588-610 | `Gateway::new`, `start_session` (sync), `invoke`, `GatewayError`, `GatewaySession`, transport-retry paths, `calculate_cost`, `InvocationSpan`/`SpanSink`, `GatewaySpanEvent` | Admission seam is synchronous; ledger check must bridge to async store | **unlocked** |
| `crates/model-gateway/src/attribution.rs` | Durable store seam | 19-26, 28-31, 33-44, 64-106 | `AttributionRow`, `AttributionStore` (async trait), `PostgresAttributionStore` (`Mutex<tokio_postgres::Client>`), `client.transaction()` … `commit()` | Transaction API precedent for the daily ledger | **unlocked** |
| `crates/model-gateway/src/facade.rs` | Facade boundary | 53, 82-105, 121, 161, 208-246 (215), 250-262, 274, 446-457, 618-629 | `FacadeHandle::bind`, `register` (sync → `start_session`), `revoke`, `FacadeEvent`, 429 mapping of `GatewayError::Budget(stop)` | Registration is the Plane-B admission point; refusal already maps to HTTP 429 with `budget_stop` string | **unlocked** |
| `crates/model-gateway/migrations/0001_model_attribution.sql` | Monetary + grant conventions | 1, 10, 23-27 | `cost_usd DOUBLE PRECISION CHECK (cost_usd >= 0)`, REVOKE/GRANT to `factory_writer` | Ledger migration copies these conventions | **unlocked** (new sibling file) |
| `crates/salsa-cli/src/migrate.rs` | Migration mechanism | 4, 12-41, 94-101, 115, 255 | `MIGRATION_LOCK_KEY = 9_002_003`, `REGISTRY`, `pg_advisory_lock`, `factory_schema_migrations`, `registry_contains_every_workspace_migration` | New migration must be added to `REGISTRY`; completeness test enforces it | **unlocked** |
| `crates/orchestration/src/lib.rs` | Planning gateway caller | 272-309 (297-299, 305), 350, 363, 397 | `landed_gateway_invoker`, `tokio_postgres::connect` via `SALSA_ATTRIBUTION_DATABASE_URL`, `Gateway::new`, `LandedGatewayInvoker` (no terminal callback), `GatewayError::Budget → InvocationFailure::Budget` | Caller 1 of 2; constructor-signature change lands here | **unlocked** |
| `crates/orchestration/src/execution/wiring.rs` | Execution gateway caller + telemetry | 63, 103, 296-333 (321, 328), 370-401 (386-399), 481 | `probabilistic_facade`, `Gateway::new`, `FacadeHandle::bind`, `TelemetrySpanSink`, `budget_clamp_truncation` span event, `format!("{:?}", failure.taxonomy)` | Caller 2 of 2; span-event precedent for a ceiling-refused event | **unlocked** |
| `crates/orchestration/src/workflow.rs` | Evidence mapping (planning) | 885, 901-937 (925-928), 1028-1033 | `record()`, `pre_invocation_budget_refusal → PreInvocationFailure::BudgetAdmissionRefused`, greppable defect-string prefix convention (`exhaustion-without-named-defects: …`) | Ceiling refusal rides existing typed field + a new greppable defect string | **unlocked** |
| `crates/orchestration/src/execution/machine.rs` | Evidence mapping (execution) | 633 | `pre_invocation_failure: None` (always) | Execution-path refusals surface as `ExecutionFailure` taxonomy, not typed field — unchanged by this ticket | **unlocked** |
| `crates/stage-runner/src/lib.rs` | Refusal taxonomy | 20-37, 44-58, 65-70, 349-357, 446-460 | `FailureTaxonomy`, `taxonomy_action`, `InvocationFailure`, exact match on `BudgetStop::AdmissionRefused` → `pre_invocation_budget_refusal: true`, exhaustive `budget_taxonomy` | New `BudgetStop` variant forces a new exhaustive-match arm here (compiler-enforced) | **unlocked** |
| `crates/stage-runner/src/execution.rs` | Plane-B refusal consumer | 76-86, 89-105, 744-747, 1388-1444 | `FacadeStop`, `FacadeRegisterError::Budget`, mapping to `ExecutionFailure`, `GatewayFacadeAccess` | Registration refusal path must represent the ceiling stop string | **unlocked** |
| `crates/contracts/src/lib.rs` | Frozen Rust mirror | 310-314, 409-430, 434-446 | `string_enum!(PreInvocationFailure {...})`, `StageRecord`, `ModelInvocation` | Must NOT change; ceiling refusal reuses `BudgetAdmissionRefused` | source crate is **unlocked**, but mirrors frozen schema — treated as frozen |
| `contracts/schemas/evidence-envelope.v2.schema.json` | Frozen schema constraint | 127, 157-161, 201-221 | `defects` free-string array; `pre_invocation_failure` **closed enum** `["budget-admission-refused", "credential-mint-failed", "dispatch-timeout"]`; zero-invocation conditional | Distinct ceiling class cannot be a new schema enum value; must ride existing value + defect string | **locked/frozen** (read-only; not modified) |
| `crates/evidence/src/lib.rs` | Evidence store API | 139-150 | `EvidenceStore::new(pool: PgPool)`, `append` | Not touched; envelope writes unchanged | **unlocked** |
| `crates/evidence/src/telemetry.rs` | Telemetry conventions | 24, 60, 418-449 | `factory.request_id` attr, `gen_ai.client.operation` span name, `model_call_span` | Reuse; no new dimensions invented | **unlocked** |
| `crates/evidence/tests/postgres.rs` | Pool-backed test harness | 1-60 (28-40) | `#[ignore]` + `FACTORY_MIGRATE_DATABASE_URL`/`FACTORY_WRITER_DATABASE_URL`, `pg_advisory_lock(106)` test lock, DROP+re-apply migration, 64-task concurrency loop | Template for ledger concurrency/restart tests | **unlocked** |
| `docs/architecture/adr/ADR-0006-model-gateway.md` | Budget doctrine | whole file | mechanisms 1-4; `expected_case_usd × safety_factor` admission; refuse-at-admission-with-reason | Ceiling is a new admission predicate in the same module, consistent with mechanism 1 | locked (read-only) |
| `docs/architecture/adr/ADR-0009-schema-migrations.md` | Migration doctrine | whole file | `salsa migrate`, embedded registry, advisory lock, per-migration transaction, drift fail-closed | Binds ledger migration to the registry path | locked (read-only) |
| `docs/tickets/phase-3/SCOPE.md` | W0-4 definition | 99-102 | "global daily cap in the model-gateway budget module alongside the existing per-request budgets; admission refuses when the ceiling is reached" | Confirms seam: gateway budget module, admission-time refusal | locked (read-only) |
| `docs/audit/remediation-plan-2026-11-29.md` | Remediation row | 41 | row 1.5 "No daily/global spend cap", status OPEN, evidence column names `config/routing.v2.toml` + refusal unit test + live refusal evidence | Row to flip in SALSA-3-04-04 under the README's ratified exception | **unlocked** (not in `.lockedfiles`) |

## 2. Flow 1 — configuration load through gateway startup

There is no long-lived gateway daemon; a `Gateway` is constructed per
planning-stage invocation and per execution facade, so "startup" means
construction on both paths, and both parse the same file:

1. **Parse/validate.** `RoutingTable` (`crates/model-gateway/src/routing.rs:8-20`)
   is produced by `RoutingTable::load` (`routing.rs:72-75`) or `FromStr`
   (`routing.rs:104` onward). Validation is fail-closed: a non-finite or
   non-positive `safety_factor` is rejected (`routing.rs:121`), a missing
   `[request_budget_defaults]` table is rejected (`routing.rs:179`), and
   every route is checked by `validate_route` (`routing.rs:242`). Errors are
   `RoutingError::{Io, Parse, Invalid}` (`routing.rs:39-43`) with
   operator-readable `Display` messages — the established startup-failure
   convention a malformed/absent ceiling key must reuse.
2. **Construction, planning path.** `landed_gateway_invoker`
   (`crates/orchestration/src/lib.rs:272`) reads
   `SALSA_ATTRIBUTION_DATABASE_URL` (`lib.rs:297-299`), connects with
   `tokio_postgres::connect`, and calls `Gateway::new`
   (`lib.rs:305`) with the parsed table, `PostgresAttributionStore`, and a
   span sink. Any error propagates as a stage failure string.
3. **Construction, execution path.** `probabilistic_facade`
   (`crates/orchestration/src/execution/wiring.rs:370`) connects via the
   same env-derived URL (`wiring.rs:63,103,386-387`), calls `Gateway::new`
   (`wiring.rs:395`), then `FacadeHandle::bind` (`wiring.rs:401`).
4. **Gateway fields.** `Gateway` holds the routing table, safety factor,
   attribution store, and span sink (`crates/model-gateway/src/lib.rs:164-170`;
   constructor at `lib.rs:172-185`).

Because both construction sites consume the one validated `RoutingTable`,
placing the ceiling in `config/routing.v2.toml` and validating it in
`routing.rs` makes an invalid ceiling fail both paths closed with a named
`RoutingError::Invalid` — no second configuration channel exists or is
needed.

## 3. Flow 2 — admission decision through provider execution

1. **Admission seam.** `Gateway::start_session`
   (`crates/model-gateway/src/lib.rs:186-207`) is the single admission
   boundary. It resolves the route and calls `BudgetSession::admit`
   (`crates/model-gateway/src/budget.rs:42-66`), which refuses with
   `BudgetStop::AdmissionRefused` when the budget is invalid, when
   `budget.cost_usd < route.expected_case_usd`, or when
   `route.expected_case_usd * safety_factor > remaining_request_usd`
   (ADR-0006 mechanism 1).
2. **Callers of the seam.** `FacadeHandle::register`
   (`crates/model-gateway/src/facade.rs:208-246`, calling `start_session` at
   `facade.rs:215`) for Plane-B CLI agents, and `Gateway::invoke`
   (`lib.rs:209-219`) for direct/planning calls. **Both `start_session` and
   `register` are synchronous functions** — the key seam constraint: a
   durable daily-ledger check at admission requires either making these
   async (touching both callers) or passing an async-capable handle that the
   caller awaits. See §9.
3. **Per-call enforcement.** `BudgetSession::check_call`
   (`budget.rs:75-105`) prices actual input, clamps output tokens, and
   refuses pre-spend with the first-call/mid-stage `BudgetStop` variants
   (mechanism 2). The provider call then executes in `GatewaySession::invoke`
   (`lib.rs:363-414`) or the transport-retry wrappers
   (`invoke_with_transport_retry` `lib.rs:416-487`,
   `relay_responses_with_transport_retry` `lib.rs:489-545`).

## 4. Flow 3 — spend attribution through persistence

1. **Cost computation.** `calculate_cost`
   (`crates/model-gateway/src/lib.rs:588-610`) converts provider usage into
   a finite, non-negative `f64` USD figure from the route's `PriceCard`
   (`routing.rs:32-37`).
2. **Session accounting.** The cost is added to the in-memory session via
   `record_attributed_spend` (`budget.rs:107-109`; call sites `lib.rs:398,
   456, 532`). Transport retries reuse ONE budget decision and record spend
   exactly once, from the attempt that succeeded; a provider failure records
   nothing.
3. **Durable write.** Each invocation writes one `AttributionRow`
   (`attribution.rs:19-26`) through `AttributionStore::write`
   (`attribution.rs:28-31`), implemented by `PostgresAttributionStore`
   holding `Mutex<tokio_postgres::Client>` (`attribution.rs:33-44`): it
   opens `client.transaction()` (`attribution.rs:64-66`), inserts into
   `model_gateway_attribution` plus input-artifact rows, and `commit()`s
   (`attribution.rs:106`). Write failures surface as `GatewayError::Store`
   (`lib.rs:127-134`) after the spend was already incurred at the provider.
4. **Pool note (ticket correction).** The gateway itself does **not** use a
   `PgPool`: `crates/model-gateway/Cargo.toml:18` depends on
   `tokio-postgres = "0.7"` and has no sqlx dependency. sqlx `PgPool` is the
   convention in evidence/approvals/orchestration-persistence/salsa-cli, but
   it is never passed to the gateway. The ledger can therefore use the same
   raw `tokio_postgres` client/transaction pattern as attribution with zero
   manifest changes; adopting sqlx in the gateway would be a new (if
   workspace-existing) dependency edge and is not required.

**Monetary representation:** `f64` USD end-to-end — `StageBudget.cost_usd`
(`budget.rs:6-10`), `calculate_cost` (`lib.rs:588`), `AttributionRow.cost_usd`
(`attribution.rs:19-26`), and `cost_usd DOUBLE PRECISION NOT NULL CHECK
(cost_usd >= 0)` (`crates/model-gateway/migrations/0001_model_attribution.sql:10`).
No fixed-point or rounding step exists anywhere on the path; comparisons are
plain `f64` arithmetic with explicit finiteness/non-negativity validation
(`budget.rs:49-57, 120-125`). The ledger must use `DOUBLE PRECISION` and the
same validation style to stay consistent; introducing a decimal type would be
an unforced divergence.

## 5. Flow 4 — refusal through error propagation, evidence, and telemetry

Producer: `BudgetStop` (`budget.rs:13-22`, 8 variants) wrapped as
`GatewayError::Budget` (`lib.rs:127-134`). Consumers, exhaustively:

1. `crates/orchestration/src/lib.rs:397` — planning invoker maps
   `GatewayError::Budget(stop)` → `InvocationFailure::Budget(stop)`.
2. `crates/stage-runner/src/lib.rs:349-357` — **exact match** on
   `InvocationFailure::Budget(BudgetStop::AdmissionRefused)` sets
   `pre_invocation_budget_refusal: true` in the run report; any other stop
   goes through `budget_taxonomy` (`lib.rs:446-460`), an **exhaustive match**
   over `BudgetStop` producing `FailureTaxonomy` (`lib.rs:20-37`) and the
   checkpoint/escalate action via `taxonomy_action` (`lib.rs:44-58`). A new
   `BudgetStop` variant is compiler-forced to be handled here.
3. `crates/orchestration/src/workflow.rs:925-928` — planning evidence maps
   `pre_invocation_budget_refusal` →
   `contracts::PreInvocationFailure::BudgetAdmissionRefused` in the stage
   record (`record()` at `workflow.rs:901-937`).
4. `crates/model-gateway/src/facade.rs:446-457` and `618-629` — facade maps
   `GatewayError::Budget(stop)` to HTTP 429 with a `budget_stop` string;
   registration-time refusal returns `FacadeRegisterError::Budget`
   (`crates/stage-runner/src/execution.rs:83-86`), mapped to
   `ExecutionFailure` at `execution.rs:744-747`.
5. `crates/orchestration/src/execution/wiring.rs:481` — execution path
   stringifies the taxonomy (`format!("{:?}", failure.taxonomy)`) into
   `DriverFailure`; the Plane-A evidence record never sets
   `pre_invocation_failure` (`crates/orchestration/src/execution/machine.rs:633`).

**Telemetry conventions to reuse (not invent):** gateway span events via
`GatewaySpanEvent` (`lib.rs:42-45`) and `InvocationSpan`/`SpanSink`
(`lib.rs:47-63`); the execution sink `TelemetrySpanSink`
(`wiring.rs:296-333`) emits `budget_clamp_truncation` as a span event
(`wiring.rs:328`) beneath `gen_ai.client.operation` spans
(`crates/evidence/src/telemetry.rs:60`, `model_call_span` at
`telemetry.rs:418-449`) carrying `factory.request_id`
(`telemetry.rs:24`). Facade-side non-sensitive events use `FacadeEvent`
(`facade.rs:82-105`). **Evidence defect-string convention:** `defects` is a
free-string array in the frozen schema
(`contracts/schemas/evidence-envelope.v2.schema.json:127`), and the
established pattern is a greppable prefix string
(`exhaustion-without-named-defects: …`, `workflow.rs:1028-1033`). A
`factory-daily-ceiling: …`-style defect string plus the existing typed
`pre_invocation_failure: budget-admission-refused` is the convention-true
representation.

## 6. Contracts compatibility (frozen-schema finding)

`pre_invocation_failure` is a **closed enum** in the frozen schema:
`["budget-admission-refused", "credential-mint-failed", "dispatch-timeout"]`
(`contracts/schemas/evidence-envelope.v2.schema.json:157-161`), mirrored by
the frozen `string_enum!(PreInvocationFailure)` in
`crates/contracts/src/lib.rs:310-314`. A new schema enum value is a contract
change and is **not** needed: the distinct factory-ceiling refusal is fully
representable without touching `contracts/*` via three existing internal
channels —

- a new variant on the internal `BudgetStop` enum (`budget.rs:13-22` — a
  gateway type, not a contract), e.g. a daily-ceiling stop, distinguishing
  it in every `match`-based consumer listed in §5;
- the evidence envelope's free-string `defects` array with a greppable
  prefix, alongside the existing `pre_invocation_failure:
  budget-admission-refused` typed value (zero-invocation stage records with
  a typed pre-invocation failure are explicitly legal per the schema
  conditionals at `evidence-envelope.v2.schema.json:201-221`);
- a gateway span event following the `budget_clamp_truncation` precedent.

No feasible design requires modifying `contracts/*`; therefore the frozen-
contract escalation rule is not triggered.

## 7. Durable persistence seam, migration mechanism

- **Migration path (ADR-0009, verified in source):** migrations live
  per-crate; the new ledger table is
  `crates/model-gateway/migrations/0002_<name>.sql` registered in the
  embedded `REGISTRY` (`crates/salsa-cli/src/migrate.rs:12-41`). The runner
  takes session advisory lock `9_002_003` (`migrate.rs:4, 94-101`), records
  into `factory_schema_migrations` with sha256 drift detection
  (`migrate.rs:115` onward), one transaction per migration. The workspace
  test `registry_contains_every_workspace_migration` (`migrate.rs:255`)
  fails if the new file is not registered. Grant convention: REVOKE from
  PUBLIC, GRANT to `factory_writer`
  (`migrations/0001_model_attribution.sql:23-27`).
- **Database API available to the gateway:** `tokio_postgres` client with
  `transaction()`/`commit()` (`attribution.rs:64-106`). UTC-day derivation
  can be done server-side in SQL (e.g. `(now() AT TIME ZONE 'utc')::date`),
  so no date/time crate is needed in `model-gateway` (its manifest,
  `crates/model-gateway/Cargo.toml`, has no chrono and must not gain
  dependencies per the ticket).

## 8. Reservation-versus-attribution lifecycle (resolved)

The ceiling cannot be enforced on attribution alone (attribution is written
*after* provider spend — §4), nor on pure reservation (actual cost diverges
from the admission estimate). Resolution — a **hybrid two-column UTC-day
ledger** `{day, reserved_usd, attributed_usd}`:

- **Admission reserves estimated spend: YES.** At `start_session`, the
  charge is exactly the mechanism-1 admission estimate already in use:
  `route.expected_case_usd × safety_factor` (`budget.rs:42-57`). Admission
  atomically requires `reserved_usd + attributed_usd + charge ≤ ceiling`
  and adds the charge; otherwise it refuses with the new ceiling stop.
- **Attribution reconciles the reservation: YES.** Each per-call attribution
  adds actual cost to `attributed_usd` and moves
  `min(cost, remaining session reserve)` out of `reserved_usd`, so a dollar
  is never counted both as reserve and as actual.
- **Reservations are final: YES (fail-closed).** No session-end release
  exists or is added: `LandedGatewayInvoker` has no terminal callback
  (`orchestration/src/lib.rs:350-363`), and facade `revoke`
  (`facade.rs:250-262`) is best-effort (process crash skips it). An
  unconsumed reserve remainder therefore strands ceiling capacity until the
  UTC-day rollover. This under-admits but can never over-admit — the
  correct direction for a safety ceiling.
- **Failed calls / retries / duplicates / crashes:** a provider failure
  writes no attribution and consumes no additional ledger (§4: spend is
  recorded exactly once per succeeded attempt; transport retries reuse one
  budget decision). A crash between reservation and attribution leaves the
  reserve standing (fail-closed, self-healing at day rollover). Duplicate
  attribution is not introduced: ledger updates ride the same transaction
  scope as the existing single attribution write per invocation
  (`attribution.rs:64-106`).
- **Why the ceiling holds under concurrency:** every admission is a single
  atomic conditional update (§9); the day total can exceed the ceiling only
  through already-admitted in-flight work whose actual cost exceeds its
  remaining reserve (the same tolerated in-flight overshoot that exists
  today on the responses-passthrough path, where the clamp is unenforceable
  on a verbatim body — `lib.rs:489-545`). New admissions at or beyond the
  ceiling are impossible.

## 9. Source-supported atomic transaction strategy

A single-statement conditional upsert, executed through the gateway's
existing `tokio_postgres` transaction API (`attribution.rs:64-106`):

```sql
INSERT INTO <ledger> (day, reserved_usd, attributed_usd)
VALUES ((now() AT TIME ZONE 'utc')::date, $charge, 0)
ON CONFLICT (day) DO UPDATE
  SET reserved_usd = <ledger>.reserved_usd + EXCLUDED.reserved_usd
  WHERE <ledger>.reserved_usd + <ledger>.attributed_usd
        + EXCLUDED.reserved_usd <= $ceiling
RETURNING day
```

Row-level locking on the conflict target serializes concurrent admissions;
zero returned rows = ceiling refusal. (First-insert-of-day needs the ceiling
check expressed for the insert arm too — an implementation detail for
SALSA-3-04-02; the primitive is standard PostgreSQL and requires no new
API.) The seam constraint from §3 stands: `start_session` and
`FacadeHandle::register` are synchronous, so SALSA-3-04-02/03 must make the
admission path async (both construction call sites are in async contexts:
`orchestration/src/lib.rs:272` and `wiring.rs:370` are async fns) or inject
an async-capable ledger handle awaited by the callers. Both options stay
within unlocked files.

**Test patterns:** pool-backed, `#[ignore]`-gated integration tests keyed on
env vars — `FACTORY_MIGRATE_DATABASE_URL`/`FACTORY_WRITER_DATABASE_URL` with
a test advisory lock, drop/re-apply of the crate migration, and a 64-task
concurrent-append loop (`crates/evidence/tests/postgres.rs:28-60`);
migration-runner tests use `SALSA_TEST_MIGRATE_DATABASE_URL`/
`SALSA_TEST_ADMIN_DATABASE_URL` (salsa-cli migrate tests). Ledger
concurrency/restart tests should copy this harness shape.

**Test commands (from `crates/`):**

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo test -p model-gateway` (ceiling unit tests, ticket row-1.5 evidence)
- DB-backed (opt-in): `cargo test -p evidence --test postgres -- --ignored`
  and `cargo test -p salsa-cli -- --ignored` with the env vars above.

## 10. Remediation-plan row

Row 1.5 verified at `docs/audit/remediation-plan-2026-11-29.md:41`:
"No daily/global spend cap" → "Global daily ceiling in gateway budget
module; admission refuses at ceiling", ticket W0-4, status OPEN, evidence
"Ceiling in `config/routing.v2.toml`; refusal unit test in
`crates/model-gateway`; live refusal evidence record". The file is **not**
matched by `.lockedfiles`; `docs/tickets/phase-3/README.md` grants the
ratified exception for flipping the status in the implementing commit
(SALSA-3-04-04's job). W0-4 wording confirmed at
`docs/tickets/phase-3/SCOPE.md:99-102`.

## 11. Affected-file inventory (for sub-tickets 02–04)

| File | Change | Lock class |
|---|---|---|
| `config/routing.v2.toml` | add validated daily-ceiling key | unlocked |
| `crates/model-gateway/src/routing.rs` | parse + fail-closed validation | unlocked |
| `crates/model-gateway/src/budget.rs` | new `BudgetStop` variant; ceiling admission predicate | unlocked |
| `crates/model-gateway/src/lib.rs` | admission seam wiring (async or ledger handle); span event | unlocked |
| `crates/model-gateway/src/attribution.rs` (or sibling module) | ledger store over `tokio_postgres` | unlocked |
| `crates/model-gateway/migrations/0002_*.sql` | new UTC-day ledger table + grants | unlocked (new) |
| `crates/salsa-cli/src/migrate.rs` | `REGISTRY` entry | unlocked |
| `crates/model-gateway/src/facade.rs` | registration refusal mapping for new stop | unlocked |
| `crates/stage-runner/src/lib.rs` | exhaustive-match arms (`budget_taxonomy`, run loop) | unlocked |
| `crates/stage-runner/src/execution.rs` | `FacadeRegisterError` handling if stop distinguished | unlocked |
| `crates/orchestration/src/lib.rs` | planning caller: constructor/seam update | unlocked |
| `crates/orchestration/src/execution/wiring.rs` | execution caller: constructor/seam update | unlocked |
| `crates/orchestration/src/workflow.rs` | ceiling defect string alongside existing typed field | unlocked |
| `docs/audit/remediation-plan-2026-11-29.md` | flip row 1.5 (final sub-ticket) | unlocked, ratified exception |
| `contracts/schemas/*`, `crates/contracts/src/lib.rs` enums | **no change** | frozen — not touched |

No locked file requires modification. No new dependency is required (the
ticket's permitted-dependencies section names none; none is needed).

## 12. Readiness decision

**IMPLEMENTATION READY.** Evidence: every implementation seam is identified
with verified citations (§§2-5, 7); the lifecycle question is resolved with
a fail-closed hybrid ledger whose concurrency safety rests on a standard
single-statement atomic upsert through an already-present database API (§§8-9);
the distinct refusal is representable without `contracts/*` changes (§6);
every producer/consumer needing change is enumerated and unlocked (§11);
the remediation row and its evidence requirements are confirmed (§10).
Constraints binding on SALSA-3-04-02/03/04: closed `pre_invocation_failure`
enum (reuse `budget-admission-refused` + defect string + span event),
synchronous admission seam (must become async or handle-injected), `f64`
USD + `DOUBLE PRECISION` monetary convention, `tokio_postgres` (not sqlx)
inside the gateway, migration via `REGISTRY` + advisory-lock runner, and
reservations that are final until UTC rollover.
