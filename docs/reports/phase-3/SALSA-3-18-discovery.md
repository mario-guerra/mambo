# SALSA-3-18 Discovery Report — Per-request timeline and spend roll-ups

**Sub-ticket:** SALSA-3-18-01 (discovery-only)
**Target ref:** `feeb37348d22d2133af4fc58a523ab6c7a978d71` ("phase-3: mark SALSA-3-17 merged")
**Deliverable:** this report; no production code, tests, migrations, manifests, or
live-database access were produced or performed.
**Verdict:** implementation-ready design established; **no frozen or locked contract
is affected**; one completion-evidence gate is defined (§2.10) rather than escalated,
because the ratified parent ticket itself mandates it.

All `file:line` citations below were read at the target ref inside this worktree.
Citation shorthand: paths are relative to `crates/` unless they start with `docs/`
or `.lockedfiles`.

---

## 1. Scope and method

Verified sources (every file listed in plan §2.1–§2.9 was read; none unavailable):

- `runs/src/lib.rs`, `runs/Cargo.toml`, `runs/tests/runs_postgres.rs`
- `salsa-cli/src/main.rs`, `salsa-cli/src/runs.rs`, `salsa-cli/src/migrate.rs`,
  `salsa-cli/src/plan.rs`, `salsa-cli/src/kill.rs`, `salsa-cli/tests/runs_cli.rs`,
  `salsa-cli/Cargo.toml`
- `contracts/src/lib.rs` (v0/v1/v2 envelope types)
- `evidence/src/lib.rs`, `evidence/migrations/0001_evidence_store.sql`
- `approvals/src/lib.rs`, `approvals/migrations/0001_approvals.sql`
- `model-gateway/migrations/0001_model_attribution.sql`,
  `model-gateway/migrations/0002_daily_spend_ledger.sql`,
  `model-gateway/src/attribution.rs`, `model-gateway/src/lib.rs`,
  `model-gateway/src/facade.rs`
- `intake/migrations/0001_intake_records.sql`,
  `intake/migrations/0002_declared_ticket_path.sql`, `intake/src/lib.rs`,
  `intake/src/store.rs`
- `orchestration/src/workflow.rs`, `orchestration/src/lib.rs`,
  `orchestration/src/execution/machine.rs`, `orchestration/src/execution/wiring.rs`,
  `stage-runner/src/execution.rs`
- `artifact-store/src/lib.rs`
- `Cargo.toml` (workspace), `Cargo.lock`, `crates/README.md`, `.lockedfiles`
- Prior frozen reports: `docs/reports/phase-3/SALSA-3-17-discovery.md`,
  `SALSA-3-17-implementation-delta.md`, `SALSA-3-17-exit-note.md`

Reproducible greps used for symbol/producer/consumer findings (run from `crates/`):

```text
grep -rn "model_gateway_attribution" --include=*.rs .
grep -rn "FROM model_gateway_attribution" --include=*.rs .
grep -n "AttributionRow {" model-gateway/src/lib.rs model-gateway/src/facade.rs
grep -n "pub async fn for_request" approvals/src/lib.rs
grep -n "stages: " salsa-cli/src/main.rs salsa-cli/src/kill.rs evidence/src/lib.rs \
        orchestration/src/execution/machine.rs
grep -n "declared_ticket_path" -r intake/src intake/migrations runs/src
grep -n "pub " runs/src/lib.rs
grep -n "sha256:" artifact-store/src/lib.rs
grep -rn "PLAN_APPROVAL_GATE" --include=*.rs salsa-cli/src
```

Key outputs are inlined as citations throughout.

---

## 2.1 The current `runs` seam (frozen SALSA-3-17 surface)

### Exported public API (all of it)

| Export | Citation |
|---|---|
| `pub const UNKNOWN: &str = "unknown"` | `runs/src/lib.rs:39` |
| `pub enum Queue` (InFlight, AwaitingRatification, Escalated, Terminal) + `as_str` | `runs/src/lib.rs:44–56`, `:59–67` |
| `pub enum SubStatus` (9 variants) + `label` | `runs/src/lib.rs:83–110`, `:114–130` |
| `pub struct RunSummary` — 9 fields, serde order frozen: `request_id: String`, `workflow_type: String`, `ticket_path: String`, `risk_tier: String`, `queue: Queue`, `sub_status: SubStatus`, `first_activity_at: DateTime<Utc>`, `last_activity_at: DateTime<Utc>`, `evidence_record_count: i64` | `runs/src/lib.rs:146–157` |
| `pub struct RunsFilter { queue: Option<Queue> }` | `runs/src/lib.rs:160–163` |
| `pub enum RunsError` | `runs/src/lib.rs:166–172` |
| `pub struct RunsStore` + `new(PgPool)` + single method `list(&RunsFilter) -> Result<Vec<RunSummary>, RunsError>` | `runs/src/lib.rs:532`, `:538`, `:551` |

### Construction, errors, SQL, ordering

- `RunsStore::new(pool: PgPool)` wraps a caller-owned pool (`runs/src/lib.rs:538`);
  error semantics fail closed: `RunsError::Database(sqlx::Error)` and
  `RunsError::Corrupt { request_id, detail }` (`runs/src/lib.rs:166–172`).
- Capability probe `CAPABILITY_SQL` (`runs/src/lib.rs:195`, executed at `:552`)
  checks `intake_records.declared_ticket_path` existence via
  `pg_catalog.pg_attribute` and selects between two projections
  (`runs/src/lib.rs:226–227`) of the run-universe query built by `runs_query()`
  (`runs/src/lib.rs:204–224`): a `UNION` of latest-evidence-per-request and
  intake-only requests, ordered `last_activity_at DESC, request_id ASC`.
- Approvals are batched in one query, `APPROVALS_SQL` (`runs/src/lib.rs:199`):
  `... WHERE request_id = ANY($1::uuid[]) ORDER BY granted_at ASC, approval_id ASC`,
  executed once per `list` (`runs/src/lib.rs:593`) — the established non-N+1 pattern.
- Classification is pure: `classify_envelope(bytes, approvals)`
  (`runs/src/lib.rs:367`).

### CLI structure and conventions

- `salsa runs` is a flat variant today: `Command::Runs { queue: Option<QueueArg>,
  json: bool }` (`salsa-cli/src/main.rs:196`); dispatch at `main.rs:430`;
  database URL from `FACTORY_WRITER_DATABASE_URL` (`main.rs:62`, `:438–441`);
  missing env → stderr `runs failed: FACTORY_WRITER_DATABASE_URL is not set`,
  exit 1 (asserted by `salsa-cli/tests/runs_cli.rs:40–50`); invalid `--queue`
  value → clap usage error, exit 2 (`runs_cli.rs:23–38`).
- Adapter conventions in `salsa-cli/src/runs.rs`: `QueueArg` (`runs.rs:29`),
  plain output = one `key=value` line per run with RFC3339 `AutoSi` Z timestamps
  (`plain_line`, `runs.rs:48–63`); `--json` = `serde_json::to_string` of
  `Vec<RunSummary>` plus trailing newline; both byte-pinned by tests
  (`runs.rs:163` plain, `runs.rs:175–194` frozen JSON bytes).
- `NOT_FOUND_EXIT_CODE: u8 = 2` (`main.rs:69`) is the existing "not found" exit
  convention (used by `artifact_get_command`, `main.rs:509–551`, not-found at `:533`).

### Frozen-contract compatibility ruling

`SALSA-3-17-implementation-delta.md` freezes: the `runs` public API above, the
plain-line format, and the exact JSON bytes of `salsa runs --json`. The proposed
extension is **purely additive** and preserves all of it byte-for-byte:

1. **Library:** add new methods to `RunsStore` (`show`, `spend`) and new public
   DTOs (§2.8). No existing type, field, serde order, SQL constant, or the `list`
   signature changes. `RunSummary` etc. remain untouched.
2. **CLI:** restructure the clap variant additively as
   `Runs { #[command(subcommand)] command: Option<RunsCommand>, queue, json }`
   with `RunsCommand::{Show { request_id, json }, Spend { json }}`. clap 4
   (workspace dep per `salsa-cli/Cargo.toml`) supports an optional subcommand
   alongside parent flags when no parent positional exists — `Command::Runs` has
   none (`main.rs:196`). Bare `salsa runs`, `salsa runs --queue X`, and
   `salsa runs --json` parse exactly as today; the frozen byte tests in
   `salsa-cli/src/runs.rs:163–194` and `salsa-cli/tests/runs_cli.rs` remain the
   regression proof and must stay green unmodified.

No frozen-contract escalation is required. If during implementation the optional
subcommand were found to change any existing `salsa runs` parse or output byte,
that is an escalation condition, not a workaround site.

---

## 2.2 Evidence timeline provenance (field-by-field matrix)

### Store identity and ordering

- `EvidenceRecord { seq: i64, request_id: String, prev_record_hash, record_hash,
  envelope: Vec<u8> }` (`evidence/src/lib.rs:18–24`) — no `inserted_at` is exposed.
- Chain read: `get_by_request_id` (`evidence/src/lib.rs:415`) —
  `SELECT ... FROM evidence_records WHERE request_id = $1::uuid ORDER BY seq`
  (`:424–425`). `seq` is the authoritative append order
  (`evidence/migrations/0001_evidence_store.sql:13` — `BIGINT UNIQUE NOT NULL CHECK (seq > 0)`);
  `request_id UUID NOT NULL` (`...sql:14`); `envelope BYTEA NOT NULL` (`:17`);
  `inserted_at TIMESTAMPTZ DEFAULT clock_timestamp()` (`:18`, not read by any
  accessor); index on `(request_id, seq)` (`:21`).
- Version dispatch: `validate_declared` (`evidence/src/lib.rs:632–634`) probes
  `schema_version` (`EvidenceSchemaVersionProbe`, `contracts/src/lib.rs:596`) and
  validates as v0/v1/v2 (`evidence-envelope.v0|v1|v2`,
  `contracts/src/lib.rs:17–19`).

### Provenance matrix

Every row: Source cites producer/accessor; Type is Rust (SQL where applicable);
History semantics are per the writer survey below.

| Field | Source | Type | Nullable | Versions | Notes |
|---|---|---|---|---|---|
| stage id | `StageRecord.stage_id` (`contracts/src/lib.rs:411`), `StageRecordV1.stage_id` (`:664`); produced at `orchestration/src/workflow.rs:932–941` (planning) and `orchestration/src/execution/machine.rs:590–606` (execution, from `CompletedStageRecord.stage_id`, `machine.rs:425–427`) | `Uuid` | required | v0, v1, v2 | equals the gateway attribution `stage_id` text — see §2.4 |
| stage name | `StageRecord.name: StageName` (v0, 15 variants, `contracts/src/lib.rs:184–200`); `StageRecordV1.name: StageNameV1` (11 variants, `:600`) | closed string enum | required | v0 names ≠ v1 names | render `as_str` verbatim; closed enums, not free text |
| kind | `StageKind` (`contracts/src/lib.rs:201`) | enum | required | all | deterministic vs probabilistic |
| verdict | `StageVerdict` (`contracts/src/lib.rs:305`): `pass\|fail\|go\|hold\|report` | closed enum | required | all | safe for verbatim rendering |
| verdict kind | `VerdictKind` (`contracts/src/lib.rs:216`) | enum | required | all | |
| defects | `StageRecord.defects` / `StageRecordV1.defects` | `Option<Vec<String>>` | nullable | all | **untrusted model-authored free text** (§3) |
| started/ended | `started_at`/`ended_at` | `DateTime<Utc>` (RFC3339 in JSON) | required | all | per-stage; no NULL case |
| attempts | `attempts` | `u64` | required | all | |
| execution plane | `execution_plane` | `Option<String>` | nullable | all | e.g. `"plane-a"` (`machine.rs:617`) |
| artifacts | `StageRecord.artifacts` (v0: arbitrary strings); `StageRecordV1.artifacts` (digest-only, schema-enforced `sha256:` + 64 hex, `contracts/src/lib.rs:664` region) | `Option<Vec<String>>` | nullable | all | v1/v2 values are already in the canonical `salsa artifact get` form (below) |
| inputs / actor / digest_lineage | `StageRecordV1` only (`contracts/src/lib.rs:664`) | `Option<...>` | nullable | v1, v2 only | absent in v0 — render only when present |
| model_invocations | `StageRecord{,V1}.model_invocations: Option<Vec<ModelInvocation>>`; `ModelInvocation` fields (`contracts/src/lib.rs:436`): provider, model, `input_tokens: u64`, `cached_input_tokens: Option<u64>`, `output_tokens: u64`, `cost_usd: Option<f64>`, accounting, imputation_method | see left | list nullable; `cost_usd`/`cached` nullable | all | execution-stage invocations are themselves derived from attribution rows (`orchestration/src/execution/wiring.rs:637–642`) |
| escalation | `EvidenceOutcome.escalation: Option<EscalationRecord>` (v0 `contracts/src/lib.rs:566`: gate, iterations, defects); `EscalationRecordV1` adds `disposition` (`:770`) | nullable | all (shape differs) | gate/defects are free text | |
| outcome status | `OutcomeStatus` (`contracts/src/lib.rs:361–367`) | closed enum | required | all | |
| approvals (in-envelope) | `EvidenceApprovalV1 { gate, approver, approved_digest, granted_at }` (`contracts/src/lib.rs:740`) | `Option<Vec<_>>` | nullable | v1, v2 | grant records carry these |
| consumptions | `EvidenceConsumptionV2 { approval_id, gate, approved_digest, consumer_key, consumed_at }` (`contracts/src/lib.rs:840`; envelope field `:805` region) | `Option<Vec<_>>` | nullable | v2 only | narration records carry exactly one (`evidence/src/lib.rs:1095`) |
| disposition | `EvidenceOutcomeV2.disposition` (`contracts/src/lib.rs:850`), `DispositionResolutionV2` (`:875`) | nullable | v2 only | |
| request_type | `EvidenceRequestTypeV1` (`contracts/src/lib.rs:623–626`) | enum | required in v1/v2; absent in v0 | v1, v2 | |

### History semantics and writer survey

Envelopes are an **append history**: each record is a complete envelope, and
different writers populate `stages` differently:

- Planning terminal (v0/v1): full ordered plan-stage history —
  `orchestration/src/workflow.rs:932–941` appends stage records in execution order.
- Execution terminal (v2): full ordered execution-stage history —
  `build_terminal_envelope` (`orchestration/src/execution/machine.rs:477–565`,
  `stages: stage_records` at `:565`).
- Derived grant/revocation records (v1): `stages: Vec::new()`
  (`salsa-cli/src/main.rs:1046–1072`, empty at `:1072`; v2 variant `:1090–1102`).
- Consumption narration (v2): `stages: Vec::new()` by design
  (`evidence/src/lib.rs:1036–1105`, empty at `:1088`; doc comment `:1030–1035`:
  "never re-asserts pipeline stages").
- Kill record: `stages: Vec::new()` (`salsa-cli/src/kill.rs:465`).

**Selected timeline strategy: deduplicated merge across all records.** Exact rules:

1. Read the full chain with `get_by_request_id` (ordered by `seq` ASC).
2. For each record, parse by declared version (dispatch identical to
   `validate_declared_envelope`, `evidence/src/lib.rs:602–628`). A record that
   fails to parse contributes one `unreadable-record` timeline event carrying its
   `seq` and `record_hash` — it never suppresses other records (degradation rule).
3. Stage identity = `stage_id` (Uuid). Merge stages from all parseable records in
   `seq` order; if a later record repeats a `stage_id`, the later record's stage
   replaces the earlier one (append-history semantics; in practice writers never
   overlap — planning stages come only from the planning terminal, execution
   stages only from the execution terminal, and all derived records carry empty
   `stages`, so replacement is defensive, not load-bearing).
4. Empty-later-envelope behavior: a later record with `stages: []` removes
   nothing (merge is additive-by-stage-id, never truncating).
5. Non-stage events are harvested per record: consumptions (v2), in-envelope
   approvals (v1/v2 grant records), escalation/disposition from the latest
   parseable record's outcome.
6. Older/unsupported declared versions degrade identically to unreadable records
   (event with `seq` + declared version string).

Nothing above invents a stage association, timestamp, artifact representation,
defect mapping, or merge rule absent from source: every input is a cited envelope
field, and the merge key is the producer-written `stage_id`.

### Canonical artifact digest form (AC: `salsa artifact get` input)

`artifact-store/src/lib.rs:185–188`:
`format!("sha256:{}", hex::encode(hasher.finalize()))` — i.e. **`sha256:` followed
by exactly 64 lowercase hex characters** (pinned by test `:224–228`).
`ArtifactStore::get` does an exact verbatim string match:
`WHERE digest = $1` (`artifact-store/src/lib.rs:142–150`), and the CLI passes the
argument through unchanged (`artifact_get_command`, `salsa-cli/src/main.rs:509–551`).
`StageRecordV1.artifacts` entries are schema-constrained to exactly this form, so
the timeline renders v1/v2 artifact strings verbatim. v0 `artifacts` are arbitrary
strings and are rendered verbatim **without** claiming `salsa artifact get`
compatibility (flagged as `v0-artifact`, not digest).

---

## 2.3 Approvals correlation semantics

Schema (`approvals/migrations/0001_approvals.sql`): `approval_id UUID PRIMARY KEY`
(`:2`), `request_id UUID NOT NULL` (`:3`), `gate TEXT` (`:4`), `state` constrained
to `reserved | consumed | revoked` (`:8–9`), `granted_at TIMESTAMPTZ NOT NULL
DEFAULT now()` (`:12`), `state_changed_at TIMESTAMPTZ` nullable (`:13`); grants
`SELECT, INSERT, UPDATE` to `factory_writer` (`:20`).

- **Association key:** `request_id` only. **No stage-level association exists** —
  the table has no stage column, and the production writer binds only
  request-scoped values (gate constant `PLAN_APPROVAL_GATE = "happy-gate"`,
  `salsa-cli/src/main.rs:875`, used at `:1409`, `:1596`).
- **State model:** `reserved` (non-terminal) → `consumed` or `revoked` (terminal);
  transitions are CAS-guarded updates setting `state_changed_at = now()`
  (`approvals/src/lib.rs:287`, `:348`).
- **Read API:** `Approvals::for_request(&self, request_id: &str)`
  (`approvals/src/lib.rs:375–387`) —
  `WHERE request_id = $1::uuid ORDER BY granted_at, approval_id` (`:380`).
  Note `ApprovalRow` (`approvals/src/lib.rs:75–84`) does **not** expose
  timestamps; the runs crate already selects them directly:
  `APPROVALS_SQL` reads `(extract(epoch FROM granted_at) * 1000000)::bigint AS
  granted_at_us` (`runs/src/lib.rs:199`) — microsecond epoch, UTC
  (`TIMESTAMPTZ`), matching the workspace convention (sqlx `chrono` feature is
  not enabled; see §2.8 numeric/timestamp conventions).
- **Ordering:** authoritative timestamp is `granted_at` (NOT NULL — no
  missing-association or null-timestamp case); deterministic order is
  `granted_at ASC, approval_id ASC`, exactly the two existing SQL precedents
  above.

**Representation ruling (per plan §2.3):** approvals are **run-level timeline
events** (`gate`, `state`, `granted_at`, `state_changed_at`, `approver`,
`approved_digest`). The parent ticket's per-stage wording cannot be satisfied
without inventing a stage association (e.g., matching `gate` text to a stage
name — unverified metadata); the plan explicitly authorizes run-level
representation in that case, so no escalation is raised. The deviation from the
ticket's literal per-stage phrasing is recorded here for the implementation plan.

---

## 2.4 Attribution schema, writes, reads, spend semantics

### Schema (`model-gateway/migrations/0001_model_attribution.sql`)

`model_gateway_attribution`:

| Column | SQL type | Nullable | Rust side |
|---|---|---|---|
| `invocation_id` | `BIGSERIAL PRIMARY KEY` | no | `i64` |
| `request_id` | `TEXT NOT NULL` | no (but any text) | `String` |
| `stage_id` | `TEXT NOT NULL` | no | `String` |
| `provider`, `model` | `TEXT NOT NULL` | no | `String` |
| `input_tokens` | `BIGINT NOT NULL CHECK (>= 0)` | no | `u64` → `i64` via `to_i64` (`model-gateway/src/attribution.rs:113–116`, rejects overflow) |
| `cached_input_tokens` | `BIGINT CHECK (>= 0)` | **yes** | `Option<u64>` |
| `output_tokens` | `BIGINT NOT NULL CHECK (>= 0)` | no | `u64` |
| `cost_usd` | `DOUBLE PRECISION NOT NULL CHECK (>= 0)` | no | `f64` |
| `accounting_class` | `TEXT CHECK (= 'gateway-metered')` | no | enum |
| `routing_table_version` | `TEXT NOT NULL` | no | `String` |
| `recorded_at` | `TIMESTAMPTZ DEFAULT CURRENT_TIMESTAMP` | effectively set | write-time ledger timestamp, not invocation duration |

`model_gateway_input_artifact_attribution`: `(invocation_id FK, artifact_id TEXT,
input_tokens BIGINT)`, `PRIMARY KEY (invocation_id, artifact_id)`. Grants:
`SELECT, INSERT` to `factory_writer`; **no UPDATE/DELETE grants** and **no index
on `request_id` or `stage_id`** (whole migration file; see §2.7 for the index
consequence).

### Write path (complete flow)

```text
model invocation → attribution writer → model_gateway_attribution
  → request_id/stage_id association → timeline/spend DTOs
```

- `GatewayRequest` (`model-gateway/src/lib.rs:91`) → `invoke` (`:259`) →
  `invoke_permitted` (`:275`) builds `AttributionRow` (`:292–315`) with
  `calculate_cost` and writes via `store.write` (`:316`). Passthrough relay path
  writes identically (`relay_responses_permitted`, `:354–381`, write at `:381`).
- `AttributionStore::write` (`model-gateway/src/attribution.rs:46–110`, INSERT at
  `:71–77`) rejects non-`gateway-metered` rows (`:48–52`) and requires `cost_usd`
  (`:60–62`) → **cost can never be NULL**; NULL-vs-zero semantics do not arise.
  Zero cost is a valid stored value.
- Identity: the facade binds `request_id`/`stage_id` from `FacadeIdentity`
  (`model-gateway/src/facade.rs:57–62`), which stage-runner populates with
  `contract.stage_id.to_string()` (`stage-runner/src/execution.rs:719–722`).
  Planning sequences the contract stage id before dispatch
  (`orchestration/src/workflow.rs:664`, `:895`; `execution_stage_id` bakes the
  sequence into UUID bytes, `workflow.rs:1027`) and records the **same** id in
  the envelope stage record (`workflow.rs:932–941`). Execution persists the
  stage id and reuses it for both the gateway call and the envelope record
  (`orchestration/src/execution/machine.rs:425–427`, `:590–606`). Therefore
  **`attribution.stage_id` equals the envelope stage record's `stage_id`
  canonical UUID text** — the verified stage association for per-stage spend.
- Cardinality: multiple rows per `(request_id, stage_id)` are valid and occur
  (retries/multiple calls per stage); existing readers aggregate or order by
  `invocation_id` (`salsa-cli/src/main.rs:3751–3768`,
  `orchestration/src/execution/wiring.rs:637–642`).
- `request_id` encoding: TEXT holding UUID canonical text on every production
  write path, but the schema admits any text (empty/malformed possible only via
  non-production writes). It cannot be SQL NULL.
- Attribution rows **can exist without** evidence, intake, header, or stage rows:
  nothing enforces referential integrity (no FK in the migration), and a request
  killed before its terminal envelope has attribution but no evidence.

### Join/cast requirement (TEXT vs UUID)

`evidence_records.request_id` is `UUID` (`evidence/migrations/0001_evidence_store.sql:14`);
`intake_records.request_id` is `UUID` (`intake/migrations/0001_intake_records.sql:20`);
`model_gateway_attribution.request_id` is `TEXT`. The join must cast the **UUID
side to text** — `ON i.request_id::text = a.request_id` — never
`a.request_id::uuid`, which raises on malformed text and would abort the whole
roll-up. Existing readers bind UUID-as-text against the TEXT column
(`salsa-cli/src/plan.rs:358–365`, `salsa-cli/src/kill.rs:833–840`,
`salsa-cli/src/main.rs:3763–3768`, `wiring.rs:637–642`), confirming the
text-side convention.

### Spend universe and deterministic `unknown` handling

**`model_gateway_attribution` is the authoritative spend universe.** The roll-up
anchors on it and every row contributes to the grand total. Deterministic
handling, none excluded from totals:

| Case | Handling |
|---|---|
| No matching evidence | row still aggregates; ticket resolves via intake join only |
| No matching intake record (incl. pre-SALSA-3-12 runs with no intake row) | ticket bucket = `unknown` (`runs::UNKNOWN`, `runs/src/lib.rs:39`) |
| `declared_ticket_path` NULL (pre-SALSA-3-21 rows) or empty | `unknown` via `COALESCE(NULLIF(i.declared_ticket_path, ''), 'unknown')` |
| Column absent entirely (pre-3-21 database) | capability probe (reuse `CAPABILITY_SQL` pattern, `runs/src/lib.rs:195`) selects a projection with constant `'unknown'` — same two-variant treatment as `list` |
| Invalid / non-UUID / empty `request_id` | the column is TEXT (valid UTF-8 by PostgreSQL invariant), so **every stored request identity is safely representable** as a per-request subtotal key; the row groups under its literal text within the `unknown` ticket bucket. A separate anomaly-entry shape is therefore unnecessary; defensively, the empty string groups as the key `""` and is rendered as-is. Cost/token totals are preserved in all cases because grouping never filters rows |
| Missing/unmatched `stage_id` (timeline) | attribution rows whose `stage_id` matches no envelope stage render as an `unattributed-stage` spend line on the run timeline — preserved, never dropped |

### Direct-SQL reconciliation query family (AC2)

Inclusion rules, join direction, NULL handling, and numeric semantics exactly
match the proposed roll-up (§2.8):

```sql
-- Grand total (must equal the roll-up grand total exactly):
SELECT coalesce(sum(cost_usd), 0)::float8        AS cost_usd,
       coalesce(sum(input_tokens), 0)::bigint    AS input_tokens,
       coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens,
       coalesce(sum(output_tokens), 0)::bigint   AS output_tokens,
       count(*)                                  AS invocations
FROM model_gateway_attribution;

-- Per-ticket groups (LEFT JOIN preserves every attribution row;
-- declared_ticket_path projection is capability-dependent, see above):
SELECT coalesce(nullif(i.declared_ticket_path, ''), 'unknown') AS ticket_path,
       coalesce(sum(a.cost_usd), 0)::float8        AS cost_usd,
       coalesce(sum(a.input_tokens), 0)::bigint    AS input_tokens,
       coalesce(sum(a.cached_input_tokens), 0)::bigint AS cached_input_tokens,
       coalesce(sum(a.output_tokens), 0)::bigint   AS output_tokens,
       count(*)                                    AS invocations
FROM model_gateway_attribution a
LEFT JOIN intake_records i ON i.request_id::text = a.request_id
GROUP BY 1
ORDER BY (ticket_path = 'unknown') ASC, ticket_path ASC;

-- Per-request subtotals within a group add "a.request_id" to SELECT/GROUP BY,
-- ordered by request_id ASC (bytewise).
```

Precedents for the aggregate shape: `salsa-cli/src/kill.rs:835–840`
(`coalesce(sum(cost_usd), 0)::float8`), `salsa-cli/src/plan.rs:358–365`.

---

## 2.5 Intake ticket-path lifecycle

- Migration `intake/migrations/0002_declared_ticket_path.sql` (SALSA-3-21):
  `ALTER TABLE intake_records ADD COLUMN declared_ticket_path TEXT` — nullable,
  no default, **no backfill**, no new grants (covered by 0001's
  `GRANT SELECT, INSERT ON intake_records ... TO factory_writer`,
  `intake/migrations/0001_intake_records.sql:53–54`, cited verbatim:
  `REVOKE ALL ... FROM PUBLIC; GRANT SELECT, INSERT ON intake_records,
  intake_dispatches TO factory_writer`).
- Registered in the migration REGISTRY (`salsa-cli/src/migrate.rs:12–57`, 11
  migrations, one database) → **readable at the target ref** on any
  fully-migrated database; absent on pre-3-21 databases → capability probe
  required (§2.4).
- Write path: set only for `RequestType::Plan` via `lint_plan_ticket`
  (`intake/src/lib.rs:369–377`; lint at `:914–935`): canonical value is
  `targets[0].paths[0]` **verbatim** from the pinned commit — **no normalization**
  beyond the lint proof. Non-plan admissions leave it NULL. Store mapping:
  field `intake/src/store.rs:38`, column list `:93–97`, INSERT bind `:157`,
  read `:247`.
- Historical rows: pre-3-21 rows are NULL; pre-3-12 runs have **no intake row at
  all** (durable admission landed with SALSA-3-12/3-16; see
  `docs/reports/phase-3/escalations.md`, E3-01 disposition).
- **Exact unknown-bucket conditions** (disjunction): no intake row for the
  attribution `request_id` (join miss, including malformed request ids), OR
  `declared_ticket_path IS NULL`, OR `declared_ticket_path = ''`, OR the column
  does not exist (pre-3-21 database → all rows `unknown`).
- The `LEFT JOIN` from attribution → intake preserves unmatched attribution rows
  by construction (join direction fixed in §2.4's query family).

---

## 2.6 Import table (proposed dependency symbols)

| Symbol | Defining file:line | Current importing file:line (example) | Proposed importer | Existing public export? | Action |
|---|---|---|---|---|---|
| `RunsStore`, `RunsError`, `Queue`, `SubStatus`, `RunSummary`, `UNKNOWN` | `runs/src/lib.rs:532/:166/:44/:83/:146/:39` | `salsa-cli/src/runs.rs:17–20` | `salsa-cli/src/runs.rs` (extended) | yes | none |
| new `RunTimeline`, `TimelineEvent`, `SpendReport`, `SpendGroup`, … (§2.8) | new in `runs/src/lib.rs` | — | `salsa-cli/src/runs.rs` | **new public `runs` exports required** | add; additive only |
| `EvidenceStore`, `EvidenceRecord` | `evidence/src/lib.rs:139/:18` | `salsa-cli/src/main.rs` (uses), `runs` already depends on `evidence` (`runs/Cargo.toml` `[dependencies] evidence`) | `runs/src/lib.rs` | yes (`pub`) | none; `get_by_request_id` (`evidence/src/lib.rs:415`) is `pub` |
| `validate_declared` / per-version envelope types | `evidence/src/lib.rs:632`; `contracts/src/lib.rs:378/:639/:805` | `runs/src/lib.rs` already imports contracts types for `classify_envelope` (`runs/src/lib.rs:367` region) | `runs/src/lib.rs` | yes | none |
| `EvidenceEnvelope{,V1,V2}`, `StageRecord{,V1}`, `ModelInvocation`, `EscalationRecord{,V1}`, `EvidenceConsumptionV2`, `EvidenceApprovalV1`, `EvidenceSchemaVersionProbe` | `contracts/src/lib.rs:378/:639/:805/:411/:664/:436/:566/:770/:840/:740/:596` | `evidence/src/lib.rs`, `salsa-cli/src/main.rs` | `runs/src/lib.rs` | yes (all `pub`) | none |
| approvals data | SQL-only via `APPROVALS_SQL` pattern (`runs/src/lib.rs:199`) | `runs/src/lib.rs:593` | same | n/a (no crate import; `runs` does not depend on `approvals`) | keep SQL-only — no new crate edge |
| attribution data | SQL-only (no read API exported by `model-gateway`; `AttributionStore` is a writer, `model-gateway/src/attribution.rs:46`) | precedent SQL readers: `salsa-cli/src/plan.rs:358`, `kill.rs:835`, `main.rs:3761`, `wiring.rs:637` | `runs/src/lib.rs` (new SELECT constants) | n/a | keep SQL-only — no new crate edge |
| intake ticket path | SQL-only via existing `runs` projections (`runs/src/lib.rs:204–227`) | `runs/src/lib.rs:552` | same | n/a | none |
| `chrono::{DateTime, Utc}`, `serde`, `serde_json`, `sqlx`, `uuid` (dev) | `runs/Cargo.toml` `[dependencies]`/`[dev-dependencies]` | `runs/src/lib.rs` | same | — | **no new dependencies** (parent ticket permits none) |

No internal-visibility obstruction found: every needed type is already `pub`, and
all cross-store data flows through SQL on the single shared database
(`salsa-cli/src/migrate.rs:12–57`), matching the SALSA-3-17 precedent of reading
`approvals` without a crate dependency.

---

## 2.7 Bounded, read-only query design

All queries are `SELECT`-only, parameterized, and anchored as follows. Grant
evidence: `factory_writer` holds `SELECT` on every relation read —
`evidence_records` (`evidence/migrations/0001_evidence_store.sql:35–37`),
`approvals` (`approvals/migrations/0001_approvals.sql:20`),
`model_gateway_attribution` + artifact-attribution (gateway migration 0001 GRANT
block), `intake_records` (`intake/migrations/0001_intake_records.sql` GRANT tail).

| # | Purpose | Anchor | Params | Join direction | Cardinality | Boundedness | Index support |
|---|---|---|---|---|---|---|---|
| Q1 | show: run header | the existing run-universe projection (`runs_query`, `runs/src/lib.rs:204–224`) **filtered** `WHERE request_id = $1` on both UNION legs | validated UUID | evidence ⟕ intake (as today) | ≤ 1 | single request id; **never `RunsStore::list` + scan** | evidence `(request_id, seq)` index (`0001_evidence_store.sql:21`); intake PK |
| Q2 | show: evidence chain | `evidence_records` via `get_by_request_id` (`evidence/src/lib.rs:415`, `WHERE request_id = $1::uuid ORDER BY seq`) | UUID | — | per-run records (small) | per-request | `(request_id, seq)` index |
| Q3 | show: approvals | `approvals`, `APPROVALS_SQL` shape with single-id filter, `ORDER BY granted_at ASC, approval_id ASC` (`runs/src/lib.rs:199` precedent) | UUID | — | per-run approvals | per-request | PK scan acceptable at current volume |
| Q4 | show: per-stage spend | `model_gateway_attribution`, `SELECT stage_id, sum/count ... WHERE request_id = $1 GROUP BY stage_id` (precedent `salsa-cli/src/main.rs:3761–3768`) | request id as TEXT | — | per-run stages | per-request | **no index on request_id** — sequential scan; acceptable at current table size, noted as future index candidate (would require a migration → out of scope) |
| Q5 | spend: per-ticket groups + per-request subtotals | `model_gateway_attribution` ⟕ `intake_records ON i.request_id::text = a.request_id` (§2.4 family) | none | LEFT JOIN from attribution (preserves all rows) | one row per (ticket, request) | full-table aggregate by design (the roll-up's universe) | seq scan; bounded by table size |
| Q6 | spend: grand total | `model_gateway_attribution` plain aggregate (§2.4 reconciliation query) | none | — | 1 row | aggregate | — |
| Q0 | capability probe | `pg_catalog.pg_attribute` (`CAPABILITY_SQL`, `runs/src/lib.rs:195`) | none | — | 1 | constant | catalog |

**N+1 prevention:** `show` executes a fixed set {Q0, Q1, Q2, Q3, Q4} — constant
query count regardless of stage/record/approval/attribution counts; all per-stage
matching happens in memory on `stage_id`. `spend` executes {Q0, Q5, Q6} — constant
count regardless of request/ticket cardinality. No loop issues queries.

**Read-only enforcement (honest statement):** there is **no dedicated reader
role** at the target ref; `FACTORY_WRITER_DATABASE_URL` (`factory_writer`) is the
only runtime credential (`salsa-cli/src/main.rs:62`) and it also holds INSERT
(and UPDATE on `approvals`/`chain_head`/daily-spend). DB-level write-prevention is
therefore **partial**: no UPDATE/DELETE grants exist on `evidence_records`,
`model_gateway_attribution`, or `intake_records` (insert-only by grant design,
`intake/migrations/0001_intake_records.sql` GRANT comment citing ADR-0007).
Runtime read-only behavior is enforced by construction — SELECT-only statements —
with the existing `runs` regression guards as coverage, not proof:
`production_sources_contain_no_sql_write_statements` (`runs/src/lib.rs:1016–1046`,
string-literal scan of `runs/src/lib.rs` **and** `../salsa-cli/src/runs.rs`,
splitting on `#[cfg(test)]`; helper `string_literals` `:1050`) and
`frozen_queries_are_selects` (`:1074–1087`). New SQL constants land in those same
scanned files, so the guard extends automatically; the implementation must add the
new constants to `frozen_queries_are_selects`. This is the accepted SALSA-3-17
precedent; a true reader role would require a migration (out of scope; noted as a
future hardening candidate, not an escalation — the plan requires identifying the
mechanism, which is as stated).

---

## 2.8 Deterministic data and rendering contracts (deferred design)

Subject to the verified compatibility in §2.1–§2.7; names are binding for the
implementation plan unless it amends them explicitly.

### Public API (additive on `RunsStore`)

```rust
impl RunsStore {
    pub async fn show(&self, request_id: &str) -> Result<Option<RunDetail>, RunsError>;
    pub async fn spend(&self) -> Result<SpendReport, RunsError>;
}
```

`show` returns `Ok(None)` for an unknown request id (CLI maps to exit 2 via the
existing `NOT_FOUND_EXIT_CODE` convention, `salsa-cli/src/main.rs:69`); invalid
UUID input is rejected in the CLI adapter before any query (precedent:
`parse_uuid`, `approvals/src/lib.rs:376`).

### DTOs (serde field order = declaration order, frozen on merge)

- `RunDetail { summary: RunSummary, events: Vec<TimelineEvent>, spend: RunSpend }`
- `TimelineEvent { at: DateTime<Utc>, kind: TimelineEventKind, /* kind-specific
  fields */ }` with `kind` one of (rank order for ties):
  `stage` (stage_id, name, kind, verdict, verdict_kind, attempts, defects,
  artifacts, started_at, ended_at, model_invocations, spend for that stage_id),
  `approval` (gate, state, approver, approved_digest, granted_at,
  state_changed_at), `consumption` (approval_id, gate, consumer_key, consumed_at),
  `escalation` (gate, iterations, defects, disposition), `unreadable-record`
  (seq, record_hash, detail), `unattributed-stage-spend` (stage_id, totals).
- `RunSpend { cost_usd: f64, input_tokens: i64, cached_input_tokens: i64,
  output_tokens: i64, invocations: i64 }`
- `SpendReport { groups: Vec<SpendGroup>, total: RunSpend }`
- `SpendGroup { ticket_path: String, totals: RunSpend,
  requests: Vec<RequestSpend> }`;
  `RequestSpend { request_id: String, totals: RunSpend }`

### Total ordering (exactly one, for all rendered timeline/approval events)

Sort key: (1) `at` ascending — stage events use `started_at`; approvals
`granted_at`; consumptions `consumed_at`; escalation uses the latest record's
last stage `ended_at` else the run's `last_activity_at`; unreadable records sort
by chain position after all timestamped events of lower `seq` — then
(2) event-kind rank (stage < approval < consumption < escalation <
unreadable-record < unattributed-stage-spend), then (3) the kind's stable id
ascending (`stage_id` / `approval_id` / `approval_id` / gate / `seq` /
`stage_id`). All production timestamps are NOT NULL (§2.2–§2.4), so the
absent-timestamp branch is defensive: an event with no derivable timestamp sorts
last within its kind by its stable id.

### Spend ordering

Groups: `ticket_path` ascending bytewise, with the `unknown` bucket **always
last** (SQL: `ORDER BY (ticket_path = 'unknown') ASC, ticket_path ASC`); grand
total rendered after all groups. Per-request subtotals within a group:
`request_id` ascending bytewise. Malformed-request entries need no distinct shape
(§2.4: every TEXT request id is representable) and obey the same `request_id`
ordering inside `unknown`. Stage-associated attribution entries on the timeline
order by the owning stage event; the `unattributed-stage-spend` events order per
the total ordering above.

### Numeric semantics

- **Cost:** `SUM(cost_usd)` computed in PostgreSQL (float8 aggregate). Both the
  roll-up and the AC2 reconciliation query use the identical SQL expression, so
  they agree exactly. Group totals and the grand total are each computed by SQL
  aggregates (one statement family) — never by re-summing group `f64`s in Rust
  (float addition is non-associative). Display formatting: `${:.2}` (existing
  precedent `salsa-cli/src/plan.rs:370–373`, `kill.rs` spend rendering); JSON
  carries the unrounded `f64`.
- **Tokens:** `SUM(bigint)` returns `numeric` in PostgreSQL; cast `::bigint` for
  fetch as `i64`. Overflow of the cast raises a deterministic PostgreSQL error →
  `RunsError::Database` (fail closed, never silent wraparound); practically
  unreachable at current volumes. `cached_input_tokens` is nullable:
  `coalesce(sum(cached_input_tokens), 0)` (SUM skips NULLs; all-NULL → 0).
  No existing-schema numeric-correctness gap → no escalation.
- **Timestamps:** the workspace does not enable sqlx's `chrono` feature; reuse
  the established `(extract(epoch FROM col) * 1000000)::bigint` +
  `DateTime::from_timestamp_micros` convention (`runs/src/lib.rs:199`,
  `intake/src/store.rs:94–95`).

### Output contracts

- Plain output: `key=value` tokens, one logical line per event/group, RFC3339
  `AutoSi` Z timestamps — reusing `plain_line` conventions
  (`salsa-cli/src/runs.rs:48–63`). Diagnostics → stderr; data → stdout
  (precedent `artifact_get_command`, `salsa-cli/src/main.rs:509–551`).
- JSON: `serde_json::to_string` of the DTO + single trailing newline, field order
  = declaration order (frozen-bytes test on merge, mirroring
  `salsa-cli/src/runs.rs:175–194`). Arrays carry the orderings defined above.
- Errors/exit codes: missing env → stderr message + exit 1
  (`salsa-cli/tests/runs_cli.rs:40–50` precedent); clap usage errors → exit 2;
  unknown request id → exit 2 (`NOT_FOUND_EXIT_CODE`, `main.rs:69`); query
  failure → stderr + exit 1. Unreadable evidence degrades per-event (§2.2),
  never failing the whole command.

---

## 2.9 Test harness, protected paths, migration behavior

- **Normative convention** (`crates/README.md`, "Database-backed tests"): create
  a uniquely named scratch database from `SALSA_TEST_ADMIN_DATABASE_URL` (owner
  `factory_migrate`), migrate via `SALSA_TEST_MIGRATE_DATABASE_URL`, exercise via
  `SALSA_TEST_WRITER_DATABASE_URL`; **refuse any database named `factory` before
  connecting**; drop with verification; gate with
  `#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]`.
- **Existing helpers to reuse** (`runs/tests/runs_postgres.rs`):
  `ensure_not_factory` (`:35`), `scratch_database_name` (`:47`), `retarget`
  (`:58`), `guarded_url` (`:76`), `try_in_scratch_database` (`:98`) — creates
  `CREATE DATABASE ... OWNER factory_migrate` (`:107`), applies migrations via
  `include_str!` (`:115–119`), `DROP DATABASE ... WITH (FORCE)` (`:131`), then
  verifies zero residue against `pg_database` (`:135–146`). Ungated guard
  regressions (no DB needed) at `:289` and `:319`.
- **Migration application for the new tests:** extend the scratch migration list
  with `model-gateway/migrations/0001_model_attribution.sql` (and only if a test
  needs it, `0002_daily_spend_ledger.sql`), mirroring the one-database REGISTRY
  (`salsa-cli/src/migrate.rs:12–57`). The existing harness already applies
  evidence/approvals/intake migrations.
- **Fixture strategy:** three fixtures — (a) multi-stage run: planning terminal
  envelope with ≥2 stages + attribution rows sharing its stage_ids + an approval
  row; (b) escalated run: terminal envelope with `outcome.escalation`; (c)
  unattributed run: attribution rows whose `request_id` has no intake row and a
  NULL `declared_ticket_path` row → both must land in `unknown` with totals
  preserved; plus the AC2 check: `spend()` grand total equals the §2.4
  reconciliation query run directly in the test.
- **Discovery compliance:** this task connected to no database and altered no
  harness.

### Prospective implementation touch-set and `.lockedfiles` audit

| Proposed path | Change | Locked? |
|---|---|---|
| `crates/runs/src/lib.rs` | additive APIs/DTOs/SQL constants | no |
| `crates/runs/tests/runs_postgres.rs` | new gated tests + fixtures | no |
| `crates/salsa-cli/src/main.rs` | `Runs` variant gains optional subcommand | no |
| `crates/salsa-cli/src/runs.rs` | `show`/`spend` adapters + frozen-output tests | no |
| `crates/salsa-cli/tests/runs_cli.rs` | offline + gated E2E conformance | no |
| `docs/reports/phase-3/SALSA-3-18-*.md` | reports/exit note | no (reports path is writable) |

`.lockedfiles` (14 globs, read at target ref) matches none of the above: no glob
covers `crates/**` or `docs/reports/phase-3/**`. No manifest, lockfile, contract
schema, or migration changes are proposed. **Conclusion: no frozen or locked
contract is affected.**

---

## 2.10 Live-acceptance completion-evidence gate (AC1–AC3)

Recorded option: **(1) an authorized procedure** — no amendment to AC1/AC3/AC7 is
proposed. Authorization derives from the ratified parent ticket itself
(`docs/tickets/phase-3/SALSA-3-18-run-timeline.md`), whose AC7 mandates an exit
note containing the live outputs of AC1–AC3; builder agents remain barred from
the live stack (phase-3 README rules), so execution is operator-owned:

- **Authorized operator role / decision owner:** the human operator (T3
  authority per `docs/policies/risk-tiers.md`; same role that executed the
  SALSA-3-17 live verification recorded in `SALSA-3-17-exit-note.md`).
- **Approved environment:** the dev-stack factory database (the one REGISTRY
  database, `salsa-cli/src/migrate.rs:12–57`).
- **Credential/access process:** the operator sources
  `FACTORY_WRITER_DATABASE_URL` from the stack environment (the binary's only
  credential path, `salsa-cli/src/main.rs:62`); no secret value is ever written
  into the exit note or any report.
- **Exact commands:**
  1. `salsa runs` and `salsa runs --json` (byte-stability check of the frozen
     list contract);
  2. `salsa runs show <request-id>` and `salsa runs show <request-id> --json`
     for at least: one multi-stage converged run, one escalated run;
  3. `salsa runs spend` and `salsa runs spend --json`.
- **Direct-SQL comparison:** run the §2.4 reconciliation queries via `psql`
  against the same database, side-by-side with the `salsa runs spend` output;
  the grand total and each group total must match exactly (same SQL aggregate
  expressions, §2.8).
- **Sanitization:** redact connection strings and hostnames; request ids,
  digests, gate names, ticket paths, and totals are non-secret and recorded
  verbatim (SALSA-3-17-exit-note precedent).
- **Evidence format and storage:** captured stdout/stderr blocks plus the psql
  comparison table embedded in `docs/reports/phase-3/SALSA-3-18-exit-note.md`.

This gate is **mandatory before implementation completion**: the implementation
ticket cannot close on disposable-database evidence alone. Any future proposal to
substitute a sanitized scratch equivalent would be an amendment to AC1/AC3/AC7
requiring explicit operator approval (option 2), which is **not** granted here.

---

## 3. UI/UX rendering constraints (for the deferred implementation)

- Preserve existing `salsa runs` behavior and frozen JSON bytes (§2.1 ruling);
  `salsa runs show <request-id> [--json]` and `salsa runs spend [--json]` are
  additive-only (verified: no parent positional, `main.rs:196`).
- Diagnostics on stderr; machine-readable output only on stdout (precedent
  `artifact_get_command`, `main.rs:509–551`; `runs failed:` stderr convention,
  `runs_cli.rs:40–50`).
- Artifact references render **only** in the verified canonical form
  `sha256:` + 64 lowercase hex (`artifact-store/src/lib.rs:185–188`) — the exact
  input `salsa artifact get` matches verbatim (`:142–150`); v0 artifact strings
  are labeled, not presented as fetchable digests.
- **Sensitive/untrusted data:** `defects` (stage and escalation) are
  model-authored free text carried verbatim (e.g.
  `contracts/src/lib.rs:566` and execution escalations,
  `machine.rs:540–550`) — untrusted content that must be treated as data (no
  interpretation; future renderers should consider control-character
  neutralization). `gate`, `ticket_path`, `approver`, `consumer_key` are
  operator/schema-constrained but still rendered as data. `verdict`,
  `verdict_kind`, `state`, `queue`, `sub_status` are closed enums — safe.
  No secrets exist in any rendered field; database URLs never appear in output.
- Reuse plain-output `key=value` lines, RFC3339 `AutoSi` Z timestamps, serde-order
  JSON + trailing newline, and the exit-code map (usage 2, not-found 2 via
  `NOT_FOUND_EXIT_CODE`, env/query failure 1) — all cited in §2.8.
- SALSA-3-19 dashboard consumes the typed `runs` DTOs (`RunDetail`,
  `SpendReport`) directly; it must never parse CLI text.

---

## 4. Phase-0 obligations

1. **Files to modify (implementation, deferred):** table in §2.9.
   This discovery commit adds only `docs/reports/phase-3/SALSA-3-18-discovery.md`.
2. **Referenced schemas/models/validators/dependencies:** envelope v0/v1/v2 types
   (`contracts/src/lib.rs`, §2.2), `validate_declared`
   (`evidence/src/lib.rs:632`), five SQL relations (§2.4–§2.5, §2.7 grants),
   REGISTRY (`migrate.rs:12–57`); **no new Cargo dependencies** (§2.6).
3. **Call-site imports:** import table, §2.6.
4. **Producer → transformer → consumer flow:** model invocation → attribution
   writer → `model_gateway_attribution` (§2.4); stage execution → envelope stage
   records → `evidence_records` (§2.2); approvals writer → `approvals` (§2.3);
   admission → `intake_records.declared_ticket_path` (§2.5); all → new
   `RunsStore::show`/`spend` (transformer) → CLI adapter / 3-19 dashboard
   (consumers).
5. **`.lockedfiles` status:** audited in §2.9 — no proposed path is locked;
   no frozen/locked contract affected.

## 5. Cross-boundary impact determinations

| Boundary | Determination |
|---|---|
| `runs` public API | Additive-only extension preserves all SALSA-3-17 frozen contracts (§2.1) |
| Existing `salsa runs` CLI | Optional nested subcommand preserves list behavior and frozen JSON bytes (§2.1) |
| `salsa-cli` conventions | Reused verbatim (§2.8, §3) |
| Evidence | All required timeline data exists across v0/v1/v2 with the cited version differences (§2.2) |
| Approvals | No stage-level association exists → run-level events, per plan authorization (§2.3) |
| Model gateway | Attribution is complete (both invoke and passthrough write paths) and numerically usable as the spend universe (§2.4) |
| Intake | `declared_ticket_path` readable at target ref; historical/missing paths map deterministically to `unknown` (§2.5) |
| PostgreSQL roles | `factory_writer` can SELECT all required relations; **no reader-only role exists** — honest partial-enforcement statement in §2.7 |
| SALSA-3-19 dashboard | Consumes typed DTOs; never CLI text (§2.8, §3) |
| Artifacts contract | Digest display is the exact `salsa artifact get` input form; no artifact-contract change (§2.2) |

## 6. Escalations

**None raised.** Checked against every plan §7 escalation condition: no frozen
`runs`/CLI/artifact contract is altered; approvals need no invented stage
metadata (plan-authorized run-level representation); evidence retains all
required timeline data; spend correctness requires no schema/writer/migration
change; `factory_writer` grants support read-only aggregation (with the honest
enforcement statement in §2.7); numeric correctness is established from existing
types (§2.8); AC1–AC3 live evidence has an authorized operator procedure
(§2.10). No implementation work is proposed as executable until a separately
approved implementation plan exists.
