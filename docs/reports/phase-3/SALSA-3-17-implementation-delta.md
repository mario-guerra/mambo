# SALSA-3-17 implementation delta: target-ref verification and API freeze

Sub-ticket SALSA-3-17-02 (documentation-only gate). **Baseline:**
`docs/reports/phase-3/SALSA-3-17-discovery.md` (the approved discovery
artifact, verified at `e74d37d`). **Target ref:**
`65ee747b2281e641fc718b61a6ae74f552286483` — the worktree this report and
the SALSA-3-17-01 implementation are built against. Every citation below
is re-verified at the target ref. The ticket's §7 Amendment (architect
rulings E1–E3, 2026-11-30) is binding input.

Verdict up front: **no material blocker**. Two factual corrections to the
discovery's writer survey (§2 below) are absorbed without any behavior
change; every other implementation-critical fact is confirmed unchanged.
No production code is modified by this sub-ticket.

---

## 1. Audit of binding inputs at the target ref

- `.lockedfiles` — unchanged from discovery §10 (same 14 globs; neither
  `crates/**` nor `docs/reports/phase-3/**` matches any glob).
- Workspace `crates/Cargo.toml` — 15 members, resolver `"3"`, workspace
  lints (`unsafe_code = "forbid"`); no `runs` member exists yet.
- Workspace `crates/Cargo.lock` — present; will change only mechanically
  when the `runs` member is added.
- `crates/salsa-cli/Cargo.toml` — deps include approvals, contracts,
  evidence, chrono 0.4.45, clap 4.5.53 (derive), serde/serde_json, sqlx
  0.8.6 (`postgres`, `runtime-tokio`; **no `chrono` feature**), tokio,
  tokio-postgres 0.7, uuid 1.29.3 (v7).
- Prospective implementation modules — none exist
  (`crates/runs/` absent; `crates/salsa-cli/src/runs.rs` absent; no
  `declared_ticket_path` string anywhere under `crates/` — verified by
  workspace-wide grep).
- Test harness conventions — `crates/README.md` "Database-backed tests"
  (normative); reference harnesses
  `crates/model-gateway/tests/ledger_postgres.rs` (factory guard
  `ensure_not_factory` :33–43, pre-connection URL guard :57–67, unique
  name :45–51, `CREATE DATABASE … OWNER factory_migrate` :131,
  `include_str!` migrations :140–147, `DROP … WITH (FORCE)` :158,
  `pg_database` zero-residue assertion :162–174, ungated guard
  regression :196–215, marker
  `#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]`)
  and `crates/gh/tests/credential_store.rs`.

## 2. Material deltas against the discovery report

Exactly two, both in the §4 writer survey's schema-version column, both
non-blocking:

| # | Discovery claim | Target-ref fact | Citation | Impact |
|---|---|---|---|---|
| D1 | Writer #2 (`salsa approve plan` grant) appends a **v2** record | The grant is a **v1** envelope: `plan_grant_envelope` builds via `derived_v1` (`crates/salsa-cli/src/main.rs:1384–1404`; `derived_v1` emits `schema_version = evidence-envelope.v1`, `request_type = plan`, empty stages, `:1034–1071`) with `approvals[]` populated and `outcome.status = accepted` | main.rs:1390, :1395–1400 | None — classification keys on status + disposition + `request_type` + `approvals[]`, all version-agnostic (v1 and v2 both carry them) |
| D2 | Writer #3 (revocation) appends a **v2** record | The revocation is a **v1** envelope: `revocation_envelope` builds via `derived_v1` with `outcome.status = escalated` and the escalation naming the revoked approval (`crates/salsa-cli/src/main.rs:1418–1441`) | main.rs:1423–1437 | None — escalated handling reads `escalation.gate`, present in v0/v1/v2 alike |

One additional precision the discovery did not state (not a delta, a
sharpening): the **v0 coded validator does not enforce
"escalated ⇒ escalation present"** — `validate_contract`
(`crates/evidence/src/lib.rs:1147–1286`) contains no such check (the
v1/v2 validators do: `:869–874`). A validated v0 escalated record may
therefore lack a diagnosis. The classifier handles this defensively
(§6 row "escalated, no diagnosis").

**No-material-delta citation list** (implementation-critical facts
re-verified unchanged at target ref):

- `evidence::validate_declared` public, version-dispatching, fail-closed
  (`crates/evidence/src/lib.rs:632–638`, dispatch `:602–628`); error type
  `EvidenceError` (`:73–89`) with `Display`/`Error`/`From<sqlx::Error>`.
- `contracts::EvidenceSchemaVersionProbe` (`crates/contracts/src/lib.rs:596`),
  v0 `EvidenceEnvelope` (`:378`, no `request_type`), `EvidenceEnvelopeV1`
  (`:639`, `request_type: EvidenceRequestTypeV1` with `plan|execute`
  `:623–626`), `EvidenceEnvelopeV2` (`:805`, optional `consumptions`
  `:825`, `outcome.disposition` `:862`).
- `contracts::OutcomeStatus` (`:361–367`:
  `pending|accepted|rejected|abandoned|escalated`), `RiskTier` (`:54`:
  `T0..T3`), `PolicyRecord.risk_tier` required in all versions (`:484–485`).
- `ApprovalStore` = `approvals::Approvals`; per-request read is
  `for_request` (`crates/approvals/src/lib.rs:375–387`). **No batch-read
  API exists** on the crate (methods: `reserve`, `consume`, `revoke`,
  `get`, `for_request` — exhaustive at target ref).
- Migrations unchanged: `crates/evidence/migrations/0001_evidence_store.sql`
  (`evidence_records` columns/`seq BIGINT UNIQUE`/`inserted_at
  TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()`; request-id index;
  `GRANT SELECT, INSERT … TO factory_writer`),
  `crates/intake/migrations/0001_intake_records.sql` (all columns NOT
  NULL; **no `declared_ticket_path` column**; `GRANT SELECT, INSERT`),
  `crates/approvals/migrations/0001_approvals.sql` (`state`
  reserved/consumed/revoked; `granted_at … DEFAULT now()`;
  `GRANT SELECT, INSERT, UPDATE … TO factory_writer`). No grant/
  consumption/revocation table beyond `approvals` exists; grants,
  consumptions, and revocations are evidence records plus `approvals`
  row state, as in discovery §4.
- Append sites and latest-envelope shapes (discovery §4 writers #1–#7)
  re-verified; apart from D1/D2 the shapes are unchanged — planning
  terminal (v0, populated stages, pending/escalated/abandoned),
  consumption narration (v2, `stages: []`, `consumptions: [entry]`,
  pending — `crates/evidence/src/lib.rs:1036–1105`), execution terminal
  (v2, `request_type = execute`, accepted/escalated —
  `crates/orchestration/src/execution/machine.rs:519–545`), kill (v2,
  abandoned — `crates/salsa-cli/src/kill.rs:448–496`), disposition
  resolution (v2, accepted/rejected with `outcome.disposition` —
  `derived_v2` main.rs:1078–1104, appended via
  `append_disposition_resolution` `crates/evidence/src/lib.rs:209`).
- CLI boundary: `Command` enum (`crates/salsa-cli/src/main.rs:78`),
  dispatch match in `main()` (`:336–424`), `database_url()` reading
  `FACTORY_WRITER_DATABASE_URL` (`:61, 426–428`), errors to stderr +
  `ExitCode::FAILURE`, `NOT_FOUND_EXIT_CODE = 2` (`:68`), per-command
  tokio runtime + `block_on`, `clap::ValueEnum` precedent for enumerated
  flags (`:277–292`; invalid value ⇒ clap usage error, exit 2), JSON via
  serde struct field order + `println!`
  (`PendingEscalation` `:1726–1733`, byte-stable assertion `:6188–6196`),
  plain output as one `key=value` line per entry (`:1853–1864`), empty
  result prints nothing and exits 0, real-binary integration tests in
  `crates/salsa-cli/tests/`.
- Nullability/defaults for `evidence_records`, `intake_records`,
  `approvals`: exactly as discovery §2 (all quoted constraints re-read
  from the migration files at target ref).
- Timestamp binding convention: the workspace deliberately does **not**
  enable sqlx's `chrono` feature; TIMESTAMPTZ round-trips as
  microsecond-epoch bigints via
  `(extract(epoch FROM col) * 1000000)::bigint` and
  `DateTime::from_timestamp_micros`
  (`crates/gh/src/persistence.rs:101–116`,
  `crates/intake/src/store.rs:91, 215–217`). The runs crate follows this
  precedent; **no new feature flags are required** (chrono `serde`
  feature is already provided via `crates/contracts/Cargo.toml`).
- Migration REGISTRY colocation: all ten migrations apply to one
  database (`crates/salsa-cli/src/migrate.rs:12–55`), so one `PgPool`
  reads `evidence_records`, `intake_records`, and `approvals`.

## 3. Run universe and activity semantics (confirmed)

Per the ticket §7 Amendment (E3) and discovery §5:

- Universe = distinct union of `evidence_records.request_id` and
  `intake_records.request_id`; exactly one summary per request id.
- Evidence-backed runs: `first_activity_at = min(inserted_at)`,
  `last_activity_at = max(inserted_at)`, `evidence_record_count =
  count(*)`, latest record = `max(seq)` (`seq` is `BIGINT UNIQUE`,
  allocated under the global chain-head lock — ties impossible).
- Intake-only runs (zero evidence rows): both activity timestamps =
  `intake_records.admitted_at`; count = 0; queue `in-flight/planning`
  (E3 ruling).
- Evidence-only runs (no intake row, pre-SALSA-3-12): preserved;
  intake-derived fields fall back per discovery §6.3 (`unknown`).
- Ordering: `last_activity_at DESC, request_id ASC`; `NULLS LAST` on the
  timestamp purely as defensive handling (a NULL is impossible for any
  union member at this schema — both sources have NOT NULL timestamps).

## 4. Ticket path: capability check and the two static query variants

`intake_records.declared_ticket_path` **does not exist at the target
ref** (workspace-wide grep over `*.rs`/`*.sql`: zero hits; the intake
migration defines no such column). SALSA-3-21 adds it later; SALSA-3-17
must work on both schema generations without a migration.

**Capability query** (read-only, system catalog, executed once per
`list` invocation — i.e. once per CLI command; never cached
cross-process, no cache table, no write, no retry loop):

```sql
SELECT EXISTS (
    SELECT 1 FROM pg_catalog.pg_attribute
    WHERE attrelid = pg_catalog.to_regclass('public.intake_records')
      AND attname = 'declared_ticket_path'
      AND attnum > 0
      AND NOT attisdropped
) AS has_declared_ticket_path
```

Rationale: the repository's schema convention is the unqualified
`public` schema (every migration creates unqualified names; the
approvals migration grants `USAGE ON SCHEMA public`). `pg_catalog` is
privilege-independent for existence checks (unlike
`information_schema.columns`, which filters by column privileges), and
`to_regclass` returns NULL (⇒ `EXISTS` false, safe fallback) if the
table itself is missing.

**Two fixed query variants** (selected after the capability check, before
loading runs; the absent-column variant never names the column):

- column present: projection `i.declared_ticket_path AS ticket_path`;
- column absent: projection `NULL::text AS ticket_path`.

Everything else in the run-universe query is byte-identical between the
variants (see §5).

**Durable ticket-path mapping (exact):**

- capability absent, or value SQL NULL, or value empty string →
  `ticket_path = "unknown"`;
- non-empty persisted value → rendered unchanged, byte-for-byte;
- never derived from pins, `target_refs`, provenance, artifacts,
  filenames, or any other non-durable source (E1 ruling: the discovery
  proved `target_refs` carries `repo@sha` pins only,
  `crates/intake/src/lib.rs:362–378`).

## 5. Frozen query shapes

One run-universe query (two projection variants per §4), one approvals
batch query. Both parameterized, production `SELECT`-only.

**Run-universe query** (`$ticket_path$` is the §4 projection):

```sql
SELECT
    u.request_id::text AS request_id,
    (extract(epoch FROM COALESCE(agg.first_activity_at, i.admitted_at))
        * 1000000)::bigint AS first_activity_at_us,
    (extract(epoch FROM COALESCE(agg.last_activity_at, i.admitted_at))
        * 1000000)::bigint AS last_activity_at_us,
    COALESCE(agg.record_count, 0)::bigint AS evidence_record_count,
    latest.envelope AS latest_envelope,
    i.risk_tier AS intake_risk_tier,
    $ticket_path$,
    (i.request_id IS NOT NULL) AS has_intake
FROM (
    SELECT request_id FROM evidence_records
    UNION
    SELECT request_id FROM intake_records
) AS u
LEFT JOIN (
    SELECT request_id,
           min(inserted_at) AS first_activity_at,
           max(inserted_at) AS last_activity_at,
           count(*)::bigint AS record_count,
           max(seq)         AS latest_seq
    FROM evidence_records
    GROUP BY request_id
) AS agg ON agg.request_id = u.request_id
LEFT JOIN evidence_records AS latest ON latest.seq = agg.latest_seq
LEFT JOIN intake_records   AS i      ON i.request_id = u.request_id
ORDER BY COALESCE(agg.last_activity_at, i.admitted_at) DESC NULLS LAST,
         u.request_id ASC
```

Notes: `UNION` (not `UNION ALL`) deduplicates the universe; the
`max(seq)` self-join selects exactly one latest record (seq is UNIQUE);
`ORDER BY u.request_id` compares UUIDs bytewise, which is identical to
lexical ordering of their canonical hex text form (the DTO carries the
text form), so the SQL order and the DTO tie-break order agree.
Timestamps come back as microsecond-epoch bigints per the workspace
convention (§2).

**Approvals batch query** — the explicit batch-loading decision:

- There is **no table-owner batch API** at the target ref (§2), and
  adding one to `crates/approvals` is outside this ticket's declared
  touch set (new read-model library + `crates/salsa-cli` only).
- Decision: **one bounded parameterized read query using a request-id
  array**, executed at most once per `list` invocation:

```sql
SELECT request_id::text AS request_id, gate, state,
       (extract(epoch FROM granted_at) * 1000000)::bigint AS granted_at_us
FROM approvals
WHERE request_id = ANY($1::uuid[])
ORDER BY granted_at ASC, approval_id ASC
```

- The single `uuid[]` bind cannot exhaust PostgreSQL's parameter limit
  regardless of run count. A generated placeholder-per-run query is
  **rejected**; per-run `ApprovalStore::for_request` calls are
  **rejected** (no N+1). Results are grouped by `request_id` in memory
  and the group is fed into classification. The approvals migration
  grants `SELECT … TO factory_writer`, so the read is permitted on the
  production role.
- At this ref no queue verdict *depends* on approvals-row state (the §6
  table keys on validated envelope shape alone — a direct consequence of
  the writer survey: every approval transition also appends an evidence
  record that becomes the latest). The grouped rows are the grant
  queue's corroborating signal and keep the classification seam
  batch-shaped for SALSA-3-18/19/20. Classification receives them;
  it never fetches them.

## 6. Queue decision table (closed — discovery §5 plus E2/E3 rulings)

Inputs: evidence count, `validate_declared` verdict on the latest
(`max(seq)`) envelope bytes, the typed envelope (declared-version
dispatch), and the request's grouped approvals rows (corroboration).

| Condition (first match wins) | Queue | Sub-status |
|---|---|---|
| Intake row, zero evidence rows (E3) | `in-flight` | `planning` |
| `validate_declared` fails on latest envelope | `escalated` | `unreadable` |
| `status = escalated`, diagnosis present | `escalated` | the `escalation.gate` value, verbatim |
| `status = escalated`, no diagnosis (v0 validator gap, §2) | `escalated` | `unknown` (metadata fallback, not a new lifecycle state) |
| `status = abandoned` | `terminal` | `abandoned` |
| `status = rejected` | `terminal` | `rejected` |
| `status = pending`, latest has non-empty `consumptions` (v2 narration) | `in-flight` | `execution-dispatched` |
| `status = pending`, otherwise (planning terminal) | `awaiting-ratification` | `converged` |
| `status = accepted`, `outcome.disposition` present (v2 resolution) | `in-flight` | `resolution-accepted` (E2) |
| `status = accepted`, `request_type = execute` | `terminal` | `completed` |
| `status = accepted`, otherwise (grant; v0/v1/v2 plan chain) | `in-flight` | `ratified` (E2) |

Every returned run gets exactly one queue; a malformed latest envelope
affects only its own run (never panics, never suppresses other runs,
never fails the whole list). No lifecycle state beyond this table is
inferred.

## 7. Frozen public API (crate `crates/runs`, package `runs`)

Crate placement: **new workspace crate `crates/runs`** (discovery §1.2
rationale confirmed at target ref: no existing read-side crate may own
cross-table reads without gaining a wrong-direction dependency edge).
Dependencies (all already in the workspace set, no new externals):
`contracts`, `evidence` (path deps), `chrono` (`serde` feature — already
in the workspace graph via contracts), `serde`, `serde_json`, `sqlx`
(`postgres`, `runtime-tokio` — same feature set as every other crate).
Dev-deps for tests: `tokio`, `uuid` (`v7`; fixture/scratch-name identity —
production code handles request ids as text and needs no uuid dep). The
scratch harness runs entirely on `sqlx` (admin, migrate, and writer legs),
so `tokio-postgres` is not needed by this crate.

```rust
/// The four operator queues (SCOPE §W3). Kebab-case serialization.
pub enum Queue { InFlight, AwaitingRatification, Escalated, Terminal }
// as_str()/serde: "in-flight" | "awaiting-ratification" | "escalated" | "terminal"

/// Typed sub-status. Fixed variants serialize kebab-case; the escalated
/// variant carries the schema-defined escalation gate verbatim.
pub enum SubStatus {
    Planning,                 // "planning"
    Converged,                // "converged"
    Ratified,                 // "ratified"
    ExecutionDispatched,      // "execution-dispatched"
    ResolutionAccepted,       // "resolution-accepted"
    EscalationGate(String),   // the gate value, verbatim
    Unreadable,               // "unreadable"
    Unknown,                  // "unknown" (escalated v0 without diagnosis)
    Abandoned,                // "abandoned"
    Rejected,                 // "rejected"
    Completed,                // "completed"
}

/// One run. Serde field declaration order is the frozen JSON key order.
pub struct RunSummary {
    pub request_id: String,               // canonical UUID text form
    pub workflow_type: String,            // "plan" | "execute" | "unknown"
    pub ticket_path: String,              // durable value or "unknown"
    pub risk_tier: String,                // "T0".."T3" | "unknown"
    pub queue: Queue,
    pub sub_status: SubStatus,
    pub first_activity_at: DateTime<Utc>, // chrono; serde = RFC 3339 UTC "Z"
    pub last_activity_at: DateTime<Utc>,
    pub evidence_record_count: i64,
}

/// Optional queue selection; `Default` = no filter.
pub struct RunsFilter { pub queue: Option<Queue> }

/// Documented error type; unreadable envelopes are never errors.
pub enum RunsError { Database(sqlx::Error), Corrupt(String) }
// impl Display + std::error::Error + From<sqlx::Error>

/// Concrete store. No trait: there is exactly one implementation and no
/// unavoidable test seam (unit tests exercise the pure classifier;
/// integration tests exercise the store against disposable PostgreSQL).
pub struct RunsStore { /* PgPool */ }
impl RunsStore {
    pub fn new(pool: sqlx::PgPool) -> Self;
    /// The single read operation. Documented for direct consumption by
    /// SALSA-3-18 (timeline), SALSA-3-19 (dashboard), SALSA-3-20
    /// (queue alerting) — library imports, never CLI-text parsing.
    pub async fn list(&self, filter: &RunsFilter)
        -> Result<Vec<RunSummary>, RunsError>;
}
```

Field-type decisions frozen here: `request_id` is `String` (canonical
UUID text — matches `EvidenceRecord.request_id` and `ApprovalRow`
precedent); timestamps are `chrono::DateTime<Utc>` reconstructed from
microsecond-epoch bigints; `workflow_type`/`ticket_path`/`risk_tier` are
`String` with the frozen value sets above (each has an `"unknown"`
fallback per discovery §6.3, which a closed enum would misrepresent);
`evidence_record_count` is `i64` (SQL `bigint`). v0 envelopes map to
`workflow_type = "plan"` (precedent `crates/evidence/src/lib.rs:1050`);
intake-only runs have no envelope, so `workflow_type = "unknown"`
(`intake_records` stores no request type — verified against the
migration). `risk_tier` prefers the latest parseable envelope's
`policy.risk_tier`, falls back to `intake_records.risk_tier`, then
`"unknown"`.

## 8. Frozen JSON byte contract (`salsa runs --json`)

- Output is `serde_json::to_string(&Vec<RunSummary>)`: a **compact,
  single-line JSON array** (no pretty-printing, no wrapper object —
  the established wrapper precedent is for objects with one list field;
  the runs index *is* the list and the array form is what SALSA-3-19/20
  byte-compatibility expects from an index).
- Written via one `println!` → **exactly one trailing newline**.
- Object keys in `RunSummary` **declaration order** (§7):
  `request_id, workflow_type, ticket_path, risk_tier, queue, sub_status,
  first_activity_at, last_activity_at, evidence_record_count`.
- Timestamps: chrono serde default = **RFC 3339, UTC, `Z` suffix**,
  subsecond digits in SI groups (0/3/6/9 digits as needed; stored
  precision is microseconds). Example: `2026-11-30T16:43:12.245123Z`.
- Queue and sub-status serialize to the §7 kebab-case strings; the
  escalated sub-status is the gate string verbatim.
- **No stdout diagnostics in JSON mode** (errors go to stderr); empty
  result is `[]` plus the newline, exit 0.
- Ordering: `last_activity_at DESC, request_id ASC`, produced by the
  library (the CLI never re-sorts).

CLI conventions verified for SALSA-3-17-01 (§2 citations): new
`Command::Runs { queue: Option<QueueArg>, json: bool }` variant +
dispatch arm; `--queue` is a `clap::ValueEnum` with values
`in-flight|awaiting-ratification|escalated|terminal` (invalid value ⇒
clap usage error on stderr, exit 2); database URL via the existing
`database_url()` helper (`FACTORY_WRITER_DATABASE_URL`; missing ⇒
`runs failed: FACTORY_WRITER_DATABASE_URL is not set` on stderr +
`ExitCode::FAILURE`); connection or query failure ⇒ stderr diagnostic +
`ExitCode::FAILURE`; plain output is one `key=value` line per run
(escalation-list precedent) carrying all nine §7 fields; empty plain
result prints nothing, exit 0.

## 9. Planned file list and locked-path audit

| Path | New/modified | Locked-glob match? |
|---|---|---|
| `crates/runs/Cargo.toml` | new | no |
| `crates/runs/src/lib.rs` | new | no |
| `crates/runs/tests/runs_postgres.rs` | new | no |
| `crates/Cargo.toml` (members += `"runs"`) | modified | no |
| `crates/Cargo.lock` (mechanical) | modified | no |
| `crates/salsa-cli/Cargo.toml` (dep += `runs`) | modified | no |
| `crates/salsa-cli/src/main.rs` (Command variant + dispatch arm + module decl) | modified | no |
| `crates/salsa-cli/src/runs.rs` (thin adapter + rendering + unit tests) | new | no |
| `crates/salsa-cli/tests/runs_cli.rs` (offline + gated CLI tests) | new | no |
| `docs/reports/phase-3/SALSA-3-17-implementation-delta.md` (this report) | new | no |
| `docs/reports/phase-3/SALSA-3-17-exit-note.md` | new | no |

Checked against every `.lockedfiles` glob at target ref: **no
violation**. No migration, schema, contract, validator, or frozen
artifact is touched. The exit-note location is
`docs/reports/phase-3/` — the repository-approved reports path.

## 10. Test obligations carried into SALSA-3-17-01

- Unit (offline, deterministic): every §6 row including both E2 rulings
  and E3; serialization spellings; ticket-path mapping (null/empty/
  absent → `"unknown"`, non-empty unchanged, never inferred); filter
  behavior; tie-break by ascending request id; exactly-one-queue;
  JSON byte contract; the production-SQL literal regression guard
  (string-literal scan of `crates/runs/src/*.rs` and
  `crates/salsa-cli/src/runs.rs` for statement-leading
  `INSERT|UPDATE|DELETE|DROP|ALTER|CREATE|GRANT|REVOKE|TRUNCATE` —
  documented as a regression guard, not runtime proof).
- Gated disposable-PostgreSQL (`crates/runs/tests/runs_postgres.rs` and
  the DB-backed half of `crates/salsa-cli/tests/runs_cli.rs`): harness
  per `crates/README.md` with factory-name refusal before any connection
  (plus ungated regression), unique scratch DB per test, three
  migrations applied (evidence + intake + approvals, mirroring the
  REGISTRY colocation), drop + zero-residue assert, the exact `#[ignore]`
  marker string; fixtures per discovery §8.2 covering all four queues,
  the unreadable case (direct scratch-DB SQL only — production code
  never writes), both ticket-path schema generations (absent column via
  the stock migration; present column via scratch-DB
  `ALTER TABLE … ADD COLUMN declared_ticket_path TEXT` — test SQL
  against a scratch DB, explicitly legal under the harness rules),
  null/empty column values, intake-only `admitted_at` semantics,
  `max(seq)` latest selection, aggregates, ordering, no-intake
  fallbacks, batch approval grouping across multiple requests, and the
  non-N+1 proof (source-level: production classification has no
  per-run approval fetch; the only approvals read is the single §5
  array query — asserted by the literal-scan test plus a multi-request
  integration fixture).

## 11. Escalations

None. No conflict with `.lockedfiles`, frozen schemas, contracts, or
ticket constraints arose at the target ref. D1/D2 are factual
corrections absorbed by the version-agnostic classifier; the ticket's §7
Amendment resolves discovery escalations E1–E3 and this report
implements those rulings verbatim. SALSA-3-17-01 may begin.
