# SALSA-3-18 implementation delta: target-ref verification and contract freeze

**Sub-ticket:** SALSA-3-18-01 (documentation-only gate; no production code,
tests, migrations, manifests, or live-database access were produced or
performed by this run).
**Baseline:** `docs/reports/phase-3/SALSA-3-18-discovery.md` (merged discovery,
verified at `feeb37348d22d2133af4fc58a523ab6c7a978d71`).
**Target ref:** `a555b661163fd649207aaf87c3a5779b4bb6b4f9` ("phase-3: mark
SALSA-3-18 discovery merged") — `git rev-parse HEAD` in worktree
`/Users/mariog/Work/fab-wt/salsa-3-18` (branch `build/salsa-3-18`).
**Worktree state at verification time:** clean — `git status` reported
"nothing to commit, working tree clean" before this report was written; this
report is the only file added by this commit.

**Verdict up front: GO** (§12). Every plan §SALSA-3-18-01 item is resolved;
no frozen or locked contract is affected; two minor citation corrections to
the discovery (§3.2) are absorbed with zero design impact.

Citation shorthand: paths are relative to `crates/` unless they start with
`docs/`, `contracts/`, or `.lockedfiles`. All `file:line` citations were
re-read at the target ref inside this worktree.

---

## 1. Scope and method

Binding inputs read in full: the converged implementation plan
(`plan-salsa-3-18-impl.md`, member SALSA-3-18-01 §2–§5), the ticket
`docs/tickets/phase-3/SALSA-3-18-run-timeline.md` (including its 2026-11-30
§2 amendment), the merged discovery report, the frozen SALSA-3-17 facts
(`docs/reports/phase-3/SALSA-3-17-implementation-delta.md`), the SALSA-3-21
facts (`docs/reports/phase-3/SALSA-3-21-exit-note.md`),
`docs/tickets/phase-3/README.md`, and `.lockedfiles`.

Verification method:

1. `git diff feeb373..a555b661` over the whole tree and over
   `crates/ contracts/ .lockedfiles .gitignore` specifically (§3.1).
2. Direct re-read of every discovery-cited seam file at the target ref with
   line-level spot checks (`sed -n`/`grep -n`) across all ten seam groups
   (§3.3).
3. Two offline technique validations, executed in the gitignored `.tmp/`
   scratch area and deleted afterwards: a clap parser-coexistence probe
   compiled against the exact lockfile-resolved clap version (§10.3) and a
   synthetic-bytestream validation of the wire-frame counting algorithm
   (§9.3). No database was contacted; no checkout other than this worktree
   was touched.

---

## 2. Target SHA and worktree state (AC: recorded)

- Target SHA: `a555b661163fd649207aaf87c3a5779b4bb6b4f9`.
- `git log --oneline -1` = `a555b66 phase-3: mark SALSA-3-18 discovery merged`.
- Worktree: **clean** before report authoring (sole parent of this commit is
  the target SHA; branch `build/salsa-3-18`).
- The DoD commands in §11 were run from this tree with only this report
  added, proving the code tree is untouched.

---

## 3. Seam-by-seam diff assessment `feeb373` → `a555b661`

### 3.1 Global result: zero code drift

`git diff --name-only feeb373..a555b661` lists exactly five files, all
documentation:

```text
docs/enterprise-gap-ledger.md                   (+1 row: gap #35)
docs/reports/phase-3/SALSA-3-18-discovery.md    (new — the discovery itself)
docs/reports/phase-3/SALSA-3-20-discovery.md    (new — unrelated ticket)
docs/tickets/phase-3/SALSA-3-18-run-timeline.md (status line PROPOSED → PLANNED)
docs/tickets/phase-3/SALSA-3-20-minimal-alerting.md (unrelated ticket)
```

`git diff --stat feeb373..a555b661 -- crates/ contracts/ .lockedfiles
.gitignore` is **empty**. Therefore every implementation, data-model, test,
manifest, lockfile, contract-schema, and migration seam cited by the
discovery is **byte-identical** between the discovery ref and the target
ref. No behavioral, type, query, import, migration, or frozen-contract
change exists between the refs.

### 3.2 Citation corrections (discovery vs. target-ref source)

Direct re-reads found two citation imprecisions in the discovery — both
present at `feeb373` as well (not drift), both design-neutral:

| # | Discovery claim | Target-ref fact | Citation | Impact |
|---|---|---|---|---|
| C1 | Evidence store has an index on `(request_id, seq)` | The index is on `(request_id)` only: `CREATE INDEX evidence_records_request_id_idx ON evidence_records (request_id)` | `evidence/migrations/0001_evidence_store.sql:21` | None. Q2's `ORDER BY seq` remains correct; the sort is simply not index-covered. Boundedness/topology analysis unchanged. |
| C2 | `0001_evidence_store.sql:18` quoted as `inserted_at TIMESTAMPTZ DEFAULT clock_timestamp()` | Actual: `inserted_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()` | `evidence/migrations/0001_evidence_store.sql:18` | None (strictly stronger: the column the design never reads is also NOT NULL). |

No other discrepancy was found in any re-read citation.

### 3.3 Per-seam verification table

Every seam below was re-read at the target ref; "unchanged" is additionally
guaranteed by §3.1. Representative re-verified citations:

| Seam | Target-ref citations re-verified | Diff verdict |
|---|---|---|
| `runs` public API | `UNKNOWN` `runs/src/lib.rs:39`; `Queue` `:44`; `SubStatus` `:83`; `RunSummary` 9 fields in frozen order `:146–157`; `RunsFilter` `:160–163`; `RunsError` `:166–172`; `RunsStore` `:532`, `new` `:538`, `list` `:551` | unchanged |
| `runs` SQL constants | `CAPABILITY_SQL` `:195`; `APPROVALS_SQL` `:199`; `runs_query()` `:204`; `TICKET_PATH_PRESENT_PROJECTION` `:222`; `TICKET_PATH_ABSENT_PROJECTION` `:223`; capability probe executed `:552`; projection select `:556/:558`; approvals batch executed `:593` | unchanged |
| `runs` internals/guards | `ApprovalRecord` `:228–233`; `classify_envelope` `:367`; `production_sources_contain_no_sql_write_statements` `:1016` (scans `runs/src/lib.rs` + `../salsa-cli/src/runs.rs`); `string_literals` `:1050`; `frozen_queries_are_selects` `:1074–1079` | unchanged |
| CLI parser/adapter | `DATABASE_URL_ENV` `salsa-cli/src/main.rs:62`; `NOT_FOUND_EXIT_CODE = 2` `:69`; flat `Runs { queue, json }` variant with **no positional** `:196–203`; dispatch `:430`; `database_url()` `:438–441`; `artifact_get_command` `:509–551` (not-found `:533` → exit 2); adapter `salsa-cli/src/runs.rs`: imports `:17–20`, `QueueArg` `:29`, `plain_line` `:48–50`, `runs_command` error conventions `:71/:78/:108`, byte-pinned plain test `:163`, frozen JSON-bytes test `:175–194` | unchanged |
| CLI tests | `invalid_queue_value_is_a_usage_error` `salsa-cli/tests/runs_cli.rs:23–26` (exit 2); `missing_database_url_fails_closed` `:40–44` (stderr + exit 1) | unchanged |
| Evidence | `EvidenceRecord` `evidence/src/lib.rs:18–24`; `EvidenceStore` `:139` (`Clone`), `new(PgPool)` `:143–147`; `get_by_request_id` `:415` (SQL `:424–425`, `ORDER BY seq`); version dispatch `:602–628`; `validate_declared` `:632–634`; narration doc + empty stages `:1030–1036/:1088`, `consumptions: Some(vec![entry])` `:1095`; migration columns `0001_evidence_store.sql:13–18`, index `:21` (C1), grants `:35–37` | unchanged |
| Contracts (v0/v1/v2) | `StageName` (15 variants) `contracts/src/lib.rs:184–200`; `StageKind` `:201`; `VerdictKind` `:216`; `StageVerdict` `:305`; `OutcomeStatus` `:361–367`; `EvidenceEnvelope` `:378`; `StageRecord` `:411`; `ModelInvocation` `:436`; `EscalationRecord { gate, iterations: u32, defects }` `:566`; `EvidenceSchemaVersionProbe` `:596`; `EvidenceEnvelopeV1` `:639`; `StageRecordV1` `:664` (digest-only artifacts); `EvidenceApprovalV1` `:740`; `EscalationDispositionV1 { text, author, ruling, defect_digests }` (adjacent); `EscalationRecordV1` + `disposition` `:770`; `EvidenceEnvelopeV2` `:805`; `EvidenceConsumptionV2 { approval_id, gate, approved_digest, consumer_key, consumed_at }` `:840`; `EvidenceOutcomeV2.disposition` `:850` region; `DispositionResolutionV2 { artifact_digest, author, resolves_evidence_seq, resolves_record_hash }` `:875` | unchanged |
| Approvals | `for_request` `approvals/src/lib.rs:375–387` (selects `approval_id, request_id, gate, approved_digest, approver, state, consumer_key, state_changed_by`; `ORDER BY granted_at, approval_id`); migration `0001_approvals.sql`: `approval_id UUID PRIMARY KEY` `:2`, `request_id UUID NOT NULL` `:3`, state CHECK `:8–9`, `granted_at … DEFAULT now()` `:12`, `state_changed_at TIMESTAMPTZ` nullable `:13`, `GRANT SELECT, INSERT, UPDATE … TO factory_writer` `:20` | unchanged |
| Model gateway | migration `0001_model_attribution.sql`: full column list incl. `request_id TEXT NOT NULL`, `stage_id TEXT NOT NULL`, `cached_input_tokens BIGINT` (nullable), `cost_usd DOUBLE PRECISION NOT NULL CHECK (>= 0)`, grants `SELECT, INSERT` only, **no index on `request_id`/`stage_id`**; writer `AttributionStore::write` `model-gateway/src/attribution.rs:46–77` (rejects non-metered `:48–52`, requires `cost_usd` `:60–62`, INSERT `:71–77`), `to_i64` overflow rejection `:113–116`; `FacadeIdentity { request_id, stage_id, stage_name }` `model-gateway/src/facade.rs:57–62` | unchanged |
| Intake | `0002_declared_ticket_path.sql`: `ALTER TABLE intake_records ADD COLUMN declared_ticket_path TEXT` (nullable, no default, no backfill, grants covered by 0001); `0001_intake_records.sql:20`: `request_id UUID PRIMARY KEY` (no join multiplication); plan-only capture `intake/src/lib.rs:369–377`; store field `intake/src/store.rs:38`, bind `:157`, read `:247` | unchanged |
| Producers | planning stage append `orchestration/src/workflow.rs:932–941` (`StageRecord { stage_id: contract.stage_id, … }`); `execution_stage_id` `:1027`; `CompletedStageRecord.stage_id` `orchestration/src/execution/machine.rs:425–427`; terminal `stages: stage_records` `:565`; `stage_record → StageRecordV1` `:590–594`; `execution_plane: Some("plane-a")` `:617`; stage-runner identity propagation `stage-runner/src/execution.rs:719–722`; kill record `stages: Vec::new()` `salsa-cli/src/kill.rs:465`; `derived_v1` empty stages `salsa-cli/src/main.rs:1046/:1072`; `derived_v2` `:1090`; `PLAN_APPROVAL_GATE = "happy-gate"` `:875` | unchanged |
| Attribution SQL-read precedents | `salsa-cli/src/plan.rs:358–365` (`coalesce(sum(cost_usd), 0)`); `salsa-cli/src/kill.rs:833–840` (`coalesce(sum(cost_usd), 0)::float8`); `query_attributions` `salsa-cli/src/main.rs:3751–3768` (`ORDER BY invocation_id`, per-stage partition); `orchestration/src/execution/wiring.rs:637–642` (bind UUID **as text** against the TEXT column) | unchanged |
| Artifact store | `get` exact-match `WHERE digest = $1` `artifact-store/src/lib.rs:142–150`; canonical digest `format!("sha256:{hex}")` `:185–188` | unchanged |
| Test harness | normative convention `crates/README.md:115–135`; helpers `runs/tests/runs_postgres.rs`: `ensure_not_factory` `:35`, `scratch_database_name` `:47`, `retarget` `:58`, `guarded_url` `:76`, `try_in_scratch_database` `:98` (create `:107`, drop WITH (FORCE) `:131`), ungated guards `:289/:319` | unchanged |
| Migrations REGISTRY | `salsa-cli/src/migrate.rs:12–57`: exactly **11** `identity:` entries (grep-counted), one database, ending `intake/0001_intake_records.sql` → `intake/0002_declared_ticket_path.sql` (`:54`) | unchanged |
| Manifests/lockfile | `crates/Cargo.toml` members include `"runs"` (`:16`); `runs/Cargo.toml` deps: chrono(serde), contracts, evidence, serde(derive), serde_json, sqlx(postgres, runtime-tokio); dev-deps: tokio(macros, rt-multi-thread), uuid(v7); `salsa-cli/Cargo.toml:15–34`: clap 4.5.53(derive), runs path dep, sqlx 0.8.6, tokio, tokio-postgres 0.7, uuid 1.29.3(v7); `Cargo.lock` resolves clap **4.6.8** (`Cargo.lock:416–417`) | unchanged |
| `.lockedfiles` | 14 globs at target ref, byte-identical to discovery §2.9's audit input | unchanged |

**Conclusion:** the discovery's entire §2.1–§2.9 fact base holds verbatim at
`a555b661`, modulo C1/C2 above.

---

## 4. Frozen SALSA-3-17 compatibility proof (AC: list/parser constraints)

The frozen surface per `SALSA-3-17-implementation-delta.md` §7–§8, confirmed
in place and byte-guarded at the target ref:

1. **Library:** `RunsStore::list(&RunsFilter) -> Result<Vec<RunSummary>,
   RunsError>` (`runs/src/lib.rs:551`), `RunSummary`'s nine fields in frozen
   declaration order (`:146–157`), `Queue`/`SubStatus` kebab-case
   serializations, `CAPABILITY_SQL`/`APPROVALS_SQL`/`runs_query()` SQL
   constants. The SALSA-3-18 design adds **only** new methods (`show`,
   `spend`) and new DTOs (§6); no existing type, field, serde order, SQL
   constant, or signature is modified.
2. **CLI plain bytes:** `plain_line` (`salsa-cli/src/runs.rs:48–63`) is
   byte-pinned by `plain_line_renders_all_nine_fields` (`:163`).
3. **CLI JSON bytes:** `json_output_bytes_are_frozen` (`:175–194`) pins the
   exact compact single-line array + trailing newline.
4. **Parser:** the flat `Runs { queue, json }` variant has **no positional
   argument** (`salsa-cli/src/main.rs:196–203`), so an optional nested
   subcommand can be added without stealing any existing token.
   `invalid_queue_value_is_a_usage_error` and
   `missing_database_url_fails_closed`
   (`salsa-cli/tests/runs_cli.rs:23–50`) pin exit-code behavior.
5. **Empirical parser proof** (§10.3): a probe crate compiled against the
   lockfile-resolved clap 4.6.8 reproduced the proposed
   `Runs { #[command(subcommand)] command: Option<RunsCommand>, queue, json }`
   shape (with `args_conflicts_with_subcommands = true`) and asserted that
   `salsa runs`, `salsa runs --queue escalated`, `salsa runs --json`, and
   `salsa runs --queue in-flight --json` parse to
   `command: None` with exactly today's flag values, and that
   `--queue nonsense` stays a clap `InvalidValue` usage error. **All
   assertions passed.** Byte-identity of list output follows: the `command:
   None` arm dispatches to the unmodified `runs_command(queue, json)` whose
   output is pinned by the tests above, which must remain green unmodified.

**Binding constraint carried into implementation:** the existing byte-pinned
tests (`salsa-cli/src/runs.rs:163–194`, `salsa-cli/tests/runs_cli.rs`) are
the regression proof and MUST NOT be modified. If any existing `salsa runs`
parse or output byte were to change, that is an escalation condition, not a
workaround site.

---

## 5. Frozen fact imports from prior reports

- **SALSA-3-17:** run universe = evidence ∪ intake; list ordering
  `last_activity_at DESC, request_id ASC`; capability-probe two-variant
  pattern; microsecond-epoch timestamp convention (no sqlx `chrono`
  feature); queue decision table; `NOT_FOUND_EXIT_CODE = 2`.
- **SALSA-3-21 exit note:** `declared_ticket_path` is nullable TEXT, written
  verbatim (`targets[0].paths[0]`, non-normalized — a stored path may contain
  spaces, e.g. the test value `docs/tickets/./SALSA-3-21  persist path.md`),
  plan-only; historical rows NULL; pre-SALSA-3-12 runs have **no intake row**;
  the live factory migration was still operator-pending at that note's time.
  Consequence adopted in §7: unknown-bucket handling must cover absent row,
  absent column, NULL, and empty string; and plain rendering must tolerate
  spaces inside ticket paths (§8.4 final-token rule).

---

## 6. The frozen additive public contract (AC: no implementation-time ambiguity)

Everything in this section is **binding** for SALSA-3-18-02/03. Serde field
order = declaration order = frozen JSON key order; all new DTOs derive
`Debug, Clone, Serialize` (plus `Deserialize` where the dashboard needs it:
all of them, for symmetry); all are exported `pub` from `crates/runs`.

### 6.1 `RunsStore` methods

```rust
impl RunsStore {
    /// Per-request timeline + spend. Ok(None) when the request id is not in
    /// the run universe (evidence ∪ intake — identical to `list`'s universe).
    pub async fn show(&self, request_id: &str) -> Result<Option<RunDetail>, RunsError>;
    /// Factory-wide spend roll-up grouped by declared ticket path.
    pub async fn spend(&self) -> Result<SpendReport, RunsError>;
}
```

- `show` treats `request_id` as canonical UUID text and binds it to
  `$1::uuid` (Q1–Q3) and `$1` TEXT (Q4). A malformed id raises a PostgreSQL
  cast error → `RunsError::Database` (fail closed). The CLI adapter rejects
  invalid UUIDs *before* any query (§10.2); SALSA-3-19 must likewise
  pre-validate (handoff note, SALSA-3-18-04).
- A request with attribution rows but neither evidence nor intake rows is
  **not** in the run universe: `show` returns `Ok(None)` for it (it is also
  absent from `salsa runs`). Its spend remains fully visible via `spend()`
  under the `unknown` bucket. Frozen decision.

### 6.2 DTOs

```rust
/// One SQL-produced aggregate row (never summed in Rust).
pub struct RunSpend {
    pub cost_usd: f64,
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub output_tokens: i64,
    pub invocations: i64,
}

pub struct RunDetail {
    pub summary: RunSummary,          // the frozen SALSA-3-17 DTO, verbatim
    pub events: Vec<TimelineEvent>,   // total order, §6.4
    pub spend: RunSpend,              // Q4's is_request_total = 1 row, §7.1
}

pub struct SpendReport {
    pub groups: Vec<SpendGroup>,      // §6.5 ordering
    pub total: RunSpend,              // Q6's single row
}

pub struct SpendGroup {
    pub ticket_path: String,          // durable value or "unknown"
    pub totals: RunSpend,             // Q5 is_ticket_total = 1 row
    pub requests: Vec<RequestSpend>,  // request_id ascending bytewise
}

pub struct RequestSpend {
    pub request_id: String,           // attribution TEXT value, verbatim
    pub totals: RunSpend,             // Q5 is_ticket_total = 0 row
}
```

### 6.3 Timeline events — exact declaration, serde tags, JSON shapes

One internally-tagged enum; tag key `"kind"`, variant names kebab-case. JSON
shape per event: `{"kind":"<variant>", "at":"<rfc3339>", …fields in
declaration order}`. The v0 stage field named `kind` (deterministic vs
probabilistic) is renamed `stage_kind` in the DTO to avoid colliding with the
serde tag — frozen decision.

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TimelineEvent {
    /// One merged pipeline stage (source: envelope stage records, §6.6).
    Stage {
        at: DateTime<Utc>,                 // = started_at
        stage_id: String,                  // canonical UUID text
        name: String,                      // StageName/StageNameV1 as_str, verbatim
        stage_kind: String,                // StageKind as_str
        verdict: String,                   // StageVerdict as_str
        verdict_kind: String,              // VerdictKind as_str
        attempts: u64,
        started_at: DateTime<Utc>,
        ended_at: DateTime<Utc>,
        execution_plane: Option<String>,
        defects: Vec<String>,              // [] when envelope field is absent
        artifacts: Vec<String>,            // verbatim strings; fetchability per §6.7
        model_invocations: Vec<contracts::ModelInvocation>, // reused type; [] when absent
        spend: Option<RunSpend>,           // Q4 stage row; None when no attribution
        schema_version: String,            // declaring record's version, verbatim (§6.7)
    },
    /// One approvals-table row (run-level; §6.8).
    Approval {
        at: DateTime<Utc>,                 // = granted_at
        approval_id: String,
        gate: String,
        state: String,                     // "reserved"|"consumed"|"revoked" verbatim
        approver: Option<String>,
        approved_digest: Option<String>,
        consumer_key: Option<String>,
        state_changed_by: Option<String>,
        granted_at: DateTime<Utc>,
        state_changed_at: Option<DateTime<Utc>>,
    },
    /// One v2 consumption entry (run-level).
    Consumption {
        at: DateTime<Utc>,                 // = consumed_at
        approval_id: String,               // Uuid rendered canonical text
        gate: String,
        approved_digest: String,
        consumer_key: String,
        consumed_at: DateTime<Utc>,
    },
    /// Latest parseable record's outcome.escalation (run-level).
    Escalation {
        at: DateTime<Utc>,                 // §6.4 rule
        gate: String,
        iterations: u32,
        defects: Vec<String>,
        disposition: Option<EscalationDisposition>, // v1+ inline disposition
    },
    /// Latest parseable record's v2 outcome.disposition (run-level).
    Disposition {
        at: DateTime<Utc>,                 // = summary.last_activity_at
        artifact_digest: String,
        author: String,
        resolves_evidence_seq: u64,
        resolves_record_hash: String,
    },
    /// A chain record that failed version dispatch or typed validation.
    UnreadableRecord {
        at: DateTime<Utc>,                 // §6.4 rule
        seq: i64,
        record_hash: String,
        detail: String,                    // validator error text, or
                                           // "unsupported schema_version <v>"
    },
    /// Attribution rows whose stage_id matches no envelope stage (§6.9).
    UnattributedStageSpend {
        at: DateTime<Utc>,                 // = summary.last_activity_at
        stage_id: String,                  // attribution TEXT value, verbatim
        spend: RunSpend,                   // that stage's Q4 row
    },
}

/// Mirror of contracts::EscalationDispositionV1 (owned by runs so the DTO
/// surface is self-contained; field-for-field identical).
pub struct EscalationDisposition {
    pub text: String,
    pub author: String,
    pub ruling: String,                    // DispositionRulingV1 as_str
    pub defect_digests: Vec<String>,
}
```

JSON output for both CLI verbs: `serde_json::to_string(&dto)` — compact,
single line — followed by exactly one `\n` via one `println!`. Byte-pinned
tests freeze the serialization on merge (mirror of
`salsa-cli/src/runs.rs:175–194`).

### 6.4 Timestamp total-order algorithm (exactly one)

Events are sorted by the composite key, ascending, using a stable sort:

1. **`at`** — per-kind source:
   - `stage` → `started_at`;
   - `approval` → `granted_at`;
   - `consumption` → `consumed_at`;
   - `escalation` → max `ended_at` over the latest parseable record's stage
     records; if that record has no stages, `summary.last_activity_at`;
   - `disposition` → `summary.last_activity_at`;
   - `unreadable-record` → the maximum `at` among events derived from
     parseable records with lower `seq` (stage and consumption events only —
     the record-derived kinds); if none exists, `summary.first_activity_at`;
   - `unattributed-stage-spend` → `summary.last_activity_at`.
2. **kind rank** — `stage` 0 < `approval` 1 < `consumption` 2 <
   `escalation` 3 < `disposition` 4 < `unreadable-record` 5 <
   `unattributed-stage-spend` 6.
3. **stable id** — `stage` → `stage_id` text; `approval`/`consumption` →
   `approval_id` text; `escalation` → `gate`; `disposition` →
   `artifact_digest`; `unreadable-record` → `seq` (numeric);
   `unattributed-stage-spend` → `stage_id` text. Text ids compare bytewise.

All production timestamps are NOT NULL (§3.3 schema rows), so no
absent-timestamp branch exists beyond the explicit rules above. Every event
carries a concrete `at`; `Option<DateTime>` never appears in the ordering.

### 6.5 Spend ordering

- Groups: `ticket_path` ascending bytewise with the `unknown` bucket always
  last — produced in SQL by `ORDER BY (ticket_path = 'unknown') ASC,
  ticket_path ASC` (§7.2); the library preserves SQL order and never
  re-sorts.
- Within a group: `request_id` ascending bytewise (SQL-produced).
- `total` is rendered after all groups.
- A genuine declared path equal to the literal `unknown` cannot occur
  (paths are lint-proven repository file paths, `intake/src/lib.rs:914–935`
  seam); the SALSA-3-17 `UNKNOWN` sentinel convention is reused knowingly.

### 6.6 Timeline derivation and stage replacement semantics

1. Read the chain via `evidence::EvidenceStore::get_by_request_id`
   (`evidence/src/lib.rs:415`; `ORDER BY seq` ASC). The store is constructed
   from the same `PgPool` as `RunsStore` (`EvidenceStore::new(pool.clone())`,
   `:143–147`; the type is `Clone` and `pub`).
2. Per record, dispatch by declared `schema_version` exactly as
   `validate_declared_envelope` (`evidence/src/lib.rs:602–628`): parse as
   v0/v1/v2 typed envelope. Parse or validation failure ⇒ one
   `unreadable-record` event (`seq`, `record_hash`, error text); an
   undeclared/unsupported version ⇒ the same event with detail
   `unsupported schema_version <value>`. A bad record never suppresses any
   other record and never panics.
3. **Stage merge:** identity = `stage_id`. Stages from all parseable records
   merge in `seq` order into a `stage_id`-keyed map; a later record carrying
   an already-seen `stage_id` **replaces** the earlier stage's entire content
   (append-history semantics).
4. **Replacement position:** position is *not* inherited from the replaced
   stage. The final event order is determined solely by §6.4 applied to the
   merged set — i.e. the replacing stage sorts by its own `started_at`.
   (Writers never overlap stage ids in practice — planning stages come only
   from the planning terminal, execution stages only from the execution
   terminal, derived records carry empty `stages` — so replacement is
   defensive.)
5. A later record with `stages: []` removes nothing (merge is
   additive-by-stage-id, never truncating).
6. Consumptions: harvested from **every** parseable v2 record's
   `consumptions[]`; exact-duplicate entries (all five fields equal)
   deduplicate to one event.
7. Escalation and disposition: harvested from the **latest parseable
   record's** outcome only. `escalation` event iff `outcome.escalation` is
   present (v0 `EscalationRecord` has no disposition → `disposition: None`);
   `disposition` event iff the latest parseable record is v2 and
   `outcome.disposition` is present. Both may coexist.
8. In-envelope v1/v2 `approvals[]` arrays are **not** rendered as events —
   the approvals table (Q3) is the single authoritative source for approval
   events; rendering both would duplicate every grant. Frozen decision.

### 6.7 v0/v1/v2 artifact labeling rules

- Every `stage` event carries `schema_version`: the declaring record's
  `schema_version` string verbatim (`evidence-envelope.v0|v1|v2`). When a
  stage was replaced (§6.6.3), the label is the **replacing** record's
  version.
- `artifacts` entries are rendered verbatim in all versions. v1/v2 entries
  are schema-constrained to the canonical `sha256:` + 64 lowercase hex form
  (`contracts/src/lib.rs:664` region) — the exact input `salsa artifact get`
  matches verbatim (`artifact-store/src/lib.rs:142–150`, digest form
  `:185–188`) — so they are copy-paste fetchable. v0 entries are arbitrary
  strings and are **not** presented as fetchable digests: in plain output
  they render under the `v0_artifact=` label instead of `artifact=` (§8.2);
  in JSON, consumers distinguish by the event's `schema_version` field. No
  per-artifact wrapper struct exists. Frozen decision.

### 6.8 Run-level approval representation

Approvals associate by `request_id` only — the `approvals` table has no
stage column (`approvals/migrations/0001_approvals.sql`, whole file) and the
production writer binds only request-scoped values (gate constant
`salsa-cli/src/main.rs:875`). Approval events are therefore run-level
timeline events carrying the full row (§6.3 `Approval` fields, from Q3). No
stage association is invented. (Discovery §2.3 ruling, re-confirmed at
target ref.)

### 6.9 Unmatched-stage-attribution representation

Q4 stage rows (`is_request_total = 0`) whose `stage_id` matches no merged
envelope stage's canonical UUID text become `unattributed-stage-spend`
events — preserved, never dropped, never silently folded into another
stage. Matching is exact string equality between the attribution `stage_id`
TEXT and the envelope `stage_id` Uuid's canonical text (the producer writes
precisely that text: `stage-runner/src/execution.rs:719–722`,
`orchestration/src/execution/machine.rs:425–427`).

---

## 7. Fixed SQL aggregate designs (AC: explicit discriminators, no Rust re-summing)

All production SQL is parameterized, static (two capability variants where
noted), and `SELECT`-only. New constants land in `runs/src/lib.rs` and are
added to `frozen_queries_are_selects` (`runs/src/lib.rs:1074`); the
string-literal write-statement guard (`:1016`) covers them automatically.
Token-sum casts to `::bigint` raise a deterministic PostgreSQL error on
overflow → `RunsError::Database` (fail closed; never wrap or truncate).

### 7.1 `show` query set — fixed topology {Q0, Q1, Q2, Q3, Q4}

- **Q0 — capability:** `CAPABILITY_SQL` verbatim (`runs/src/lib.rs:195`).
- **Q1 — header:** the existing `runs_query(projection)` SELECT
  (`runs/src/lib.rs:204–224`) with every universe leg filtered to one id;
  projection chosen by Q0 between the existing
  `TICKET_PATH_PRESENT_PROJECTION`/`TICKET_PATH_ABSENT_PROJECTION`
  (`:222–223`). Exact shape (single bind, used on all three filterable
  legs):

```sql
SELECT
    u.request_id::text AS request_id,
    (extract(epoch FROM COALESCE(agg.first_activity_at, i.admitted_at)) * 1000000)::bigint AS first_activity_at_us,
    (extract(epoch FROM COALESCE(agg.last_activity_at,  i.admitted_at)) * 1000000)::bigint AS last_activity_at_us,
    COALESCE(agg.record_count, 0)::bigint AS evidence_record_count,
    latest.envelope AS latest_envelope,
    i.risk_tier AS intake_risk_tier,
    $ticket_path_projection$,
    (i.request_id IS NOT NULL) AS has_intake
FROM (
    SELECT request_id FROM evidence_records WHERE request_id = $1::uuid
    UNION
    SELECT request_id FROM intake_records  WHERE request_id = $1::uuid
) AS u
LEFT JOIN (
    SELECT request_id,
           min(inserted_at) AS first_activity_at,
           max(inserted_at) AS last_activity_at,
           count(*)::bigint AS record_count,
           max(seq)         AS latest_seq
    FROM evidence_records
    WHERE request_id = $1::uuid
    GROUP BY request_id
) AS agg ON agg.request_id = u.request_id
LEFT JOIN evidence_records AS latest ON latest.seq = agg.latest_seq
LEFT JOIN intake_records   AS i      ON i.request_id = u.request_id
```

  Zero rows ⇒ `show` returns `Ok(None)` **without executing Q2–Q4** (the
  not-found topology is exactly {Q0, Q1}). One row ⇒ the header `RunSummary`
  is built by the same row-mapping and `classify_envelope` path as `list`
  (shared private helper; purely internal refactor, no public change).
- **Q2 — chain:** `EvidenceStore::get_by_request_id` (existing pub API,
  `evidence/src/lib.rs:415`): `SELECT seq, request_id::text,
  prev_record_hash, record_hash, envelope FROM evidence_records WHERE
  request_id = $1::uuid ORDER BY seq`.
- **Q3 — approvals (superset of `APPROVALS_SQL`'s columns, single-id):**

```sql
SELECT approval_id::text AS approval_id, gate, state, approver,
       approved_digest, consumer_key, state_changed_by,
       (extract(epoch FROM granted_at) * 1000000)::bigint        AS granted_at_us,
       (extract(epoch FROM state_changed_at) * 1000000)::bigint  AS state_changed_at_us
FROM approvals
WHERE request_id = $1::uuid
ORDER BY granted_at ASC, approval_id ASC
```

  `state_changed_at` is nullable → `Option<i64>` → `Option<DateTime<Utc>>`.
  The same rows feed both the internal `ApprovalRecord` classification input
  (`runs/src/lib.rs:228–233`) and the `approval` events — one query, two
  in-memory mappings.
- **Q4 — stage spend + request total, one statement, explicit
  discriminator (`GROUPING(stage_id)`):**

```sql
SELECT GROUPING(stage_id)::int AS is_request_total,
       stage_id,
       coalesce(sum(cost_usd), 0)::float8              AS cost_usd,
       coalesce(sum(input_tokens), 0)::bigint          AS input_tokens,
       coalesce(sum(cached_input_tokens), 0)::bigint   AS cached_input_tokens,
       coalesce(sum(output_tokens), 0)::bigint         AS output_tokens,
       count(*)::bigint                                AS invocations
FROM model_gateway_attribution
WHERE request_id = $1
GROUP BY GROUPING SETS ((stage_id), ())
ORDER BY is_request_total ASC, stage_id ASC
```

  `$1` is the canonical UUID text bound against the TEXT column (never
  `a.request_id::uuid` — the §3.3 precedent readers bind text). **Mapping
  rule (prevents Rust re-summing):** rows with `is_request_total = 0`
  (`stage_id` NOT NULL) populate per-stage `RunSpend`s; the single
  `is_request_total = 1` row (`stage_id` NULL) maps **directly** to
  `RunDetail.spend`. Rust never adds two aggregate rows together.
  **Empty-attribution behavior:** the `()` grouping set yields exactly one
  row over zero input rows — all-zero totals, `invocations = 0` — so
  `RunDetail.spend` is the zero `RunSpend`, there are no stage-spend rows,
  and every stage event carries `spend: None`.

### 7.2 `spend` query set — fixed topology {Q0, Q5, Q6}

- **Q0 — capability:** `CAPABILITY_SQL` verbatim.
- **Q5 — grouped ticket/request totals, one statement, explicit
  discriminator (`GROUPING(request_id)`).** Column-present variant:

```sql
SELECT GROUPING(request_id)::int AS is_ticket_total,
       ticket_path,
       request_id,
       coalesce(sum(cost_usd), 0)::float8              AS cost_usd,
       coalesce(sum(input_tokens), 0)::bigint          AS input_tokens,
       coalesce(sum(cached_input_tokens), 0)::bigint   AS cached_input_tokens,
       coalesce(sum(output_tokens), 0)::bigint         AS output_tokens,
       count(*)::bigint                                AS invocations
FROM (
    SELECT coalesce(nullif(i.declared_ticket_path, ''), 'unknown') AS ticket_path,
           a.request_id, a.cost_usd, a.input_tokens,
           a.cached_input_tokens, a.output_tokens
    FROM model_gateway_attribution a
    LEFT JOIN intake_records i ON i.request_id::text = a.request_id
) AS t
GROUP BY GROUPING SETS ((ticket_path, request_id), (ticket_path))
ORDER BY (ticket_path = 'unknown') ASC, ticket_path ASC,
         is_ticket_total ASC, request_id ASC
```

  Column-absent variant (selected by Q0; **never names the column, and drops
  the join entirely** — the join's only purpose is path resolution):

```sql
... FROM (
    SELECT 'unknown'::text AS ticket_path,
           a.request_id, a.cost_usd, a.input_tokens,
           a.cached_input_tokens, a.output_tokens
    FROM model_gateway_attribution a
) AS t ...
```

  (identical outer SELECT/GROUP BY/ORDER BY). `intake_records.request_id`
  is PRIMARY KEY (`intake/migrations/0001_intake_records.sql:20`), so the
  LEFT JOIN cannot multiply rows; the join direction preserves every
  attribution row. **Mapping rule:** `is_ticket_total = 0` rows
  (`request_id` NOT NULL) → `RequestSpend.totals`; `is_ticket_total = 1`
  rows (`request_id` NULL) → `SpendGroup.totals`. Rust groups rows by
  `ticket_path` preserving SQL order; it never sums.
- **Q6 — grand total** (identical to the AC2 direct-SQL reconciliation
  query — same expressions, byte-for-byte):

```sql
SELECT coalesce(sum(cost_usd), 0)::float8              AS cost_usd,
       coalesce(sum(input_tokens), 0)::bigint          AS input_tokens,
       coalesce(sum(cached_input_tokens), 0)::bigint   AS cached_input_tokens,
       coalesce(sum(output_tokens), 0)::bigint         AS output_tokens,
       count(*)::bigint                                AS invocations
FROM model_gateway_attribution;
```

  The single row maps directly to `SpendReport.total`.
  **Empty-attribution behavior:** Q5's grouping sets contain no `()` set,
  so zero input rows ⇒ zero result rows ⇒ `groups: []`; Q6 is a plain
  aggregate ⇒ one all-zero row ⇒ `total` is the zero `RunSpend`.

### 7.3 Unknown-ticket-path behavior (exhaustive disjunction)

A row lands in the `unknown` bucket iff **any** of: (a) no intake row for
its `request_id` (join miss — including malformed/non-UUID/empty TEXT ids,
which can never match a `uuid::text` cast); (b) `declared_ticket_path IS
NULL` (pre-SALSA-3-21 rows); (c) `declared_ticket_path = ''`;
(d) the column does not exist (pre-3-21 database → capability variant →
all rows `unknown`). Grouping never filters: every attribution row
contributes to exactly one group, its request subtotal, and the grand
total. An empty-string `request_id` groups under the key `""` and renders
as-is (every TEXT value is representable; no anomaly shape needed).

### 7.4 Reconciliation family (AC2, for member 05 and the operator)

Grand total: Q6 verbatim. Per-ticket: Q5's ticket-total rows
(`is_ticket_total = 1`) — the operator's psql comparison uses the same
statement, so product and reconciliation values are produced by the
**identical PostgreSQL aggregate expressions** (float8 `sum(cost_usd)`;
`numeric` token sums cast `::bigint`); exact equality is well-defined.

### 7.5 Numeric and timestamp conventions

- Costs: `f64` carried unrounded in JSON; plain output formats `{:.2}`
  (`salsa-cli/src/plan.rs:370–373` precedent).
- Tokens/counts: `i64` from `::bigint` casts.
- Timestamps: `(extract(epoch FROM col) * 1000000)::bigint` +
  `DateTime::from_timestamp_micros` (workspace convention; sqlx `chrono`
  feature deliberately not enabled). RFC 3339 UTC `Z`, `SecondsFormat::AutoSi`
  in plain output; chrono serde default in JSON.

---

## 8. CLI UX definitions (AC: commands, help, errors; frozen grammar)

### 8.1 Parser shape (frozen)

```rust
Runs {
    // on the variant: #[command(args_conflicts_with_subcommands = true)]
    #[command(subcommand)]
    command: Option<RunsCommand>,
    #[arg(long, value_enum)]
    queue: Option<runs::QueueArg>,   // existing field, unchanged
    #[arg(long)]
    json: bool,                      // existing field, unchanged
}

enum RunsCommand {
    /// Render one run's timeline: stages, verdicts, artifacts, approvals,
    /// spend (SALSA-3-18). Read-only.
    Show {
        /// The run's request id (UUID).
        request_id: uuid::Uuid,      // clap FromStr validation
        /// Emit the run detail as compact JSON.
        #[arg(long)]
        json: bool,
    },
    /// Render spend roll-ups grouped by declared ticket path (SALSA-3-18).
    /// Read-only.
    Spend {
        /// Emit the spend report as compact JSON.
        #[arg(long)]
        json: bool,
    },
}
```

Dispatch: `command: None` → the **unmodified** `runs_command(queue, json)`;
`Some(Show { .. })`/`Some(Spend { .. })` → new adapters in
`salsa-cli/src/runs.rs` following `runs_command`'s structure (per-command
runtime, pool connect, `pool.close()`).

### 8.2 `salsa runs show <request-id>` plain output (frozen grammar)

Line ordering: (1) one header line, (2) event lines in §6.4 total order,
each followed by its continuation lines, (3) one `total` line. Timestamps
RFC 3339 UTC `Z` (`AutoSi`). Costs `{:.2}`. Missing optional scalar values
render as the token value `-`. **Sanitization rule:** every rendered value
that is not a closed enum, digest, UUID, timestamp, or number has each
control character (U+0000–U+001F, U+007F) replaced with U+FFFD; free-text
values (`defect`, `detail`, `disposition_text`) and space-capable values
(ticket paths, attribution ids) appear only as the **final token** of their
line. Diagnostics go to stderr; data to stdout.

1. Header line: `plain_line(&summary)` verbatim — byte-identical to the
   run's own `salsa runs` line (reuses the frozen function,
   `salsa-cli/src/runs.rs:48–63`).
2. Event primary lines (token order frozen exactly as written):

```text
event=stage at=<ts> stage_id=<uuid> name=<name> stage_kind=<kind> verdict=<verdict> verdict_kind=<vk> attempts=<n> started_at=<ts> ended_at=<ts> execution_plane=<p|-> schema_version=<v> spend_usd=<c|-> input_tokens=<n|-> cached_input_tokens=<n|-> output_tokens=<n|-> invocations=<n|->
event=approval at=<ts> approval_id=<uuid> gate=<g> state=<s> approver=<a|-> approved_digest=<d|-> consumer_key=<k|-> state_changed_by=<b|-> granted_at=<ts> state_changed_at=<ts|->
event=consumption at=<ts> approval_id=<uuid> gate=<g> approved_digest=<d> consumer_key=<k> consumed_at=<ts>
event=escalation at=<ts> gate=<g> iterations=<n> disposition_ruling=<r|-> disposition_author=<a|->
event=disposition at=<ts> artifact_digest=<d> author=<a> resolves_evidence_seq=<n> resolves_record_hash=<h>
event=unreadable-record at=<ts> seq=<n> record_hash=<h>
event=unattributed-stage-spend at=<ts> spend_usd=<c> input_tokens=<n> cached_input_tokens=<n> output_tokens=<n> invocations=<n> stage_id=<text>
```

   (The stage line's `spend_*` tokens come from the stage's Q4 row; all `-`
   when `spend: None`. The unattributed event's `stage_id` is last — it is
   arbitrary TEXT.)
3. Continuation lines, two-space indented, in this order per event:
   - stage: one `  artifact=<value>` per artifact for v1/v2 stages, or one
     `  v0_artifact=<value>` per artifact for v0 stages (§6.7) — v1/v2
     values are the exact copy-paste input of `salsa artifact get`; then one
     `  defect=<text>` per defect.
   - escalation: one `  defect=<text>` per defect; then, if disposition is
     present, one `  disposition_text=<text>` line and one
     `  disposition_defect_digest=<d>` per digest.
   - unreadable-record: one `  detail=<text>` line.
4. Final line:
   `total cost_usd=<c> input_tokens=<n> cached_input_tokens=<n> output_tokens=<n> invocations=<n>`
   — mapped from `RunDetail.spend` (the Q4 request-total row).

Plain output deliberately omits per-invocation detail; `--json` carries
`model_invocations` in full. Frozen decision.

### 8.3 `salsa runs show <request-id> --json`

`serde_json::to_string(&RunDetail)` + exactly one trailing newline. No
stdout diagnostics in JSON mode.

### 8.4 `salsa runs spend` plain output (frozen grammar)

Groups in §6.5 order; `unknown` last; grand total last. Per group: one
group line, then its request lines (two-space indented, `request_id`
ascending). Ticket paths and request ids are final tokens (they may contain
spaces — §5).

```text
group cost_usd=<c> input_tokens=<n> cached_input_tokens=<n> output_tokens=<n> invocations=<n> ticket=<path>
  request cost_usd=<c> input_tokens=<n> cached_input_tokens=<n> output_tokens=<n> invocations=<n> request_id=<id>
...
total cost_usd=<c> input_tokens=<n> cached_input_tokens=<n> output_tokens=<n> invocations=<n>
```

Empty attribution: zero group/request lines, the all-zero `total` line,
exit 0. `--json`: `serde_json::to_string(&SpendReport)` + one newline.

### 8.5 Help, errors, exit codes (frozen)

| Case | Behavior |
|---|---|
| `salsa runs --help` | Gains a Commands section listing `show` and `spend` with the §8.1 doc strings. The existing `--queue`/`--json` help strings are unchanged. (Help text was never part of the SALSA-3-17 byte freeze — only plain/JSON data output was pinned; additive help is in-contract.) |
| Invalid UUID to `show` | clap `value_parser` (via `uuid::Uuid: FromStr`) rejects it **before any code runs**: usage error on stderr, exit 2, zero queries. `uuid` is already a direct `salsa-cli` dependency (`salsa-cli/Cargo.toml:34`). |
| Parent flag mixed with a subcommand (e.g. `salsa runs --json spend`, `salsa runs spend --queue terminal`) | clap usage error (ArgumentConflict / UnknownArgument), exit 2 — enforced by `args_conflicts_with_subcommands = true`; probe-verified (§10.3). |
| Missing request (`show` → `Ok(None)`) | stderr `runs failed: request not found: <request-id>`; exit `NOT_FOUND_EXIT_CODE` (2) — the `artifact_get_command` not-found convention (`salsa-cli/src/main.rs:533`). |
| `FACTORY_WRITER_DATABASE_URL` unset | stderr `runs failed: FACTORY_WRITER_DATABASE_URL is not set`; exit 1 (existing convention, `salsa-cli/src/runs.rs:71`). |
| Connection/query/read-model failure | stderr `runs failed: <error>`; exit 1 (existing convention, `:78/:108`). |
| Success | data on stdout, exit 0; empty data per §8.2/§8.4. |

### 8.6 Nested-subcommand coexistence proof

The flat `Runs` variant has no positional argument
(`salsa-cli/src/main.rs:196–203`), so no existing token can be captured by a
subcommand name. Empirically (§10.3, clap 4.6.8 — the exact lockfile
resolution): all four frozen invocations parse to `command: None` with
identical flag values; `runs --queue nonsense` remains `InvalidValue`;
`runs bogus` becomes `InvalidSubcommand` (it is a usage error today too —
`UnknownArgument` — same exit-2 class; bare/`--queue`/`--json` are the only
frozen invocations). `runs show` without an id is
`MissingRequiredArgument` (exit 2).

---

## 9. Query-topology observation method with N+1 negative control (AC: defined and validated)

### 9.1 The instrument: a counting TCP relay (test-only, std-only)

A gated integration test (member 03/05) starts an in-test TCP relay built
exclusively on `std::net::{TcpListener, TcpStream}` and `std::thread` — **no
production change, no new dependency, no new feature flag** (std is always
available; the existing dev-dep tokio is untouched). The relay:

1. Listens on `127.0.0.1:0`; the test rewrites the scratch writer URL's
   host/port to the relay (reusing the harness's `retarget` URL machinery,
   `runs/tests/runs_postgres.rs:58`) and appends `sslmode=disable` so the
   byte stream stays plaintext.
2. For each accepted connection, spawns forwarding threads and parses the
   **frontend** (client→server) byte stream incrementally:
   - first frame(s) are untyped (`int32 len` + payload): the startup
     message, preceded by SSLRequest (code 80877103) or GSSENCRequest
     (80877104) if the client sends one — these are skipped and leave the
     parser in startup state;
   - every subsequent frame is tagged (`1-byte tag` + `int32 len` including
     itself);
   - the counter increments on tag `B` (Bind — one extended-query-protocol
     execution, counted even when the prepared statement is cached) and tag
     `Q` (simple query). `executions = count(B) + count(Q)`.
3. All connections share one atomic counter.

### 9.2 Measurement protocol and assertions

- The test builds the production `PgPool` with `max_connections(1)` through
  the relay, runs one warm-up statement, snapshots the counter, invokes the
  operation under test, and takes the delta.
- **Fixed-topology assertions:** `show` on a found request ⇒ delta == **5**
  ({Q0, Q1, Q2, Q3, Q4}); `show` not-found ⇒ delta == **2** ({Q0, Q1});
  `spend` ⇒ delta == **3** ({Q0, Q5, Q6}). Each assertion is repeated at two
  fixture cardinalities (e.g. 2 vs. 8 stages / 1 vs. 4 tickets ×
  requests): the deltas must be **equal across cardinalities** — this
  distinguishes the fixed operations from per-item operations.
- **Negative control:** the same test then executes a deliberate per-item
  loop (for each of N stage ids, one
  `SELECT 1 FROM model_gateway_attribution WHERE stage_id = $1` through the
  same pool) and asserts the delta equals N and therefore **grows linearly
  with N**. A harness that fails to detect this loop fails the test — the
  instrument's sensitivity is itself asserted on every run.

### 9.3 Technique validation performed in this member (no database)

Static/source-only validation, as required:

- **Framing algorithm:** a synthetic-bytestream check (Python, run in the
  gitignored `.tmp/`, deleted after) implemented the exact parser state
  machine of §9.1 and fed it realistic streams — startup message,
  Parse/Describe/Sync preparation, N × Bind/Execute/Sync, one simple Query,
  Terminate — across whole-buffer delivery, byte-at-a-time delivery, and
  200 random segmentations per size for N ∈ {0, 1, 3, 7, 25}, plus an
  SSLRequest-prefixed stream, plus the negative-control delta (streams with
  2 vs. 12 Binds ⇒ delta exactly 10). Result:
  `PASSED (5 sizes x 202 segmentations, SSL-prefix case, negative-control delta = 10)`
  — zero failures. The counting rule is insensitive to read-boundary
  placement and detects per-item growth.
- **Protocol facts relied on** (PostgreSQL frontend/backend protocol 3.x):
  untyped startup/SSLRequest frames; tagged frames thereafter; one `B`
  (Bind) per extended-protocol execution regardless of statement caching —
  which is precisely why prepared-statement counting (e.g.
  `pg_prepared_statements`) was **rejected**: a cached-statement N+1 loop
  issues one Parse but N Binds, so only Bind-counting detects it.
  `pg_stat_statements` was rejected because it requires
  `shared_preload_libraries` on the test server — not guaranteed by the
  harness contract. The relay needs nothing from the server.
- sqlx routes `query`/`query_scalar` through the extended protocol
  (Bind-counted) and `raw_sql` through simple `Q` frames; both tags are
  counted, so the metric covers every execution path the production code
  and the harness use.

---

## 10. Locked files, dependencies, and offline probes (AC: target-ref results)

### 10.1 `.lockedfiles` audit at target ref

`.lockedfiles` at `a555b661` contains 14 globs (byte-identical to the
discovery's audit input; §3.1). Every prospective SALSA-3-18 modified path
checked against every glob:

| Prospective path | Change | Locked-glob match |
|---|---|---|
| `crates/runs/src/lib.rs` | additive DTOs/methods/SQL constants | none |
| `crates/runs/tests/runs_postgres.rs` | new gated tests, fixtures, relay | none |
| `crates/salsa-cli/src/main.rs` | `Runs` variant gains optional subcommand | none |
| `crates/salsa-cli/src/runs.rs` | `show`/`spend` adapters + frozen-output tests | none |
| `crates/salsa-cli/tests/runs_cli.rs` | offline + gated conformance tests | none |
| `docs/reports/phase-3/SALSA-3-18-*.md` | this report, exit note, handoff record | none (`docs/reports/phase-3/` is the writable reports path) |

No glob covers `crates/**` or `docs/reports/phase-3/**`. No contract schema,
policy, ADR, workflow, infra, `.lockedfiles`, `.gitignore`, or `AGENTS.md`
path is touched. **No locked or frozen contract is affected.**

### 10.2 No-new-dependency proof (manifests + lockfile)

Everything the frozen design needs already exists at the target ref:

- `runs/Cargo.toml`: `chrono` (serde), `contracts`, `evidence`, `serde`
  (derive), `serde_json`, `sqlx` (postgres, runtime-tokio); dev-deps
  `tokio` (macros, rt-multi-thread), `uuid` (v7). The timeline needs
  `contracts` envelope types and `evidence::EvidenceStore` — both present;
  the relay (§9.1) uses `std` only; **no manifest line changes in
  `crates/runs`**.
- `salsa-cli/Cargo.toml:15–34`: `clap` 4.5.53 (derive), `runs`, `serde_json`,
  `sqlx`, `tokio`, `uuid` 1.29.3 — everything §8 needs, including
  `uuid::Uuid` for the clap value parser. **No manifest line changes in
  `crates/salsa-cli`.**
- Workspace `crates/Cargo.toml`: `runs` already a member (`:16`).
- `crates/Cargo.lock`: already resolves every needed crate (clap 4.6.8,
  sqlx 0.8.6, uuid 1.29.3, …); with zero manifest changes the lockfile is
  untouched by implementation.

Ticket §6 permits no new dependencies; **none is required**: no new crate,
no new path dep, no new feature flag, no lockfile churn.

### 10.3 Clap coexistence probe (offline, scratch-only)

A standalone probe crate (gitignored `.tmp/clap-probe`, deleted after use;
never part of the workspace or any commit) pinned `clap = "=4.6.8"` — the
exact lockfile resolution — and reproduced the §8.1 parser shape including
`args_conflicts_with_subcommands = true`. Assertions, all passed:

- `["salsa","runs"]` ⇒ `Runs { command: None, queue: None, json: false }`;
- `["salsa","runs","--queue","escalated"]` ⇒ `command: None, queue: Some(Escalated)`;
- `["salsa","runs","--json"]` ⇒ `command: None, json: true`;
- `["salsa","runs","--queue","in-flight","--json"]` ⇒ both flags, `command: None`;
- `["salsa","runs","--queue","nonsense"]` ⇒ `ErrorKind::InvalidValue`;
- `["salsa","runs","show","<uuid>"]` / `+ --json` ⇒ `Some(Show { .. })`;
- `["salsa","runs","spend"]` / `+ --json` ⇒ `Some(Spend { .. })`;
- `["salsa","runs","show"]` ⇒ `MissingRequiredArgument`;
- `["salsa","runs","bogus"]` ⇒ `InvalidSubcommand`;
- `["salsa","runs","--json","spend"]` ⇒ `ArgumentConflict`;
- `["salsa","runs","spend","--queue","terminal"]` ⇒ `UnknownArgument`.

Output: `ALL PARSE ASSERTIONS PASSED`.

---

## 11. Definition-of-Done results (run from `crates/` with only this report added)

- `cargo fmt --check` — clean (§13 transcript).
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — all tests pass (ignored = the DB/infra-gated
  suites, as always).

Since this commit adds only a documentation file, green DoD doubles as
proof that the code tree is untouched at the target ref.

---

## 12. Verdict

**GO.**

Checked against every plan §SALSA-3-18-01 unresolved-item condition: the
target ref is source-verified with zero code drift from the discovery ref
(§3); every public contract item — DTOs, enums, serde shapes, JSON key
order, timeline event types, timestamp total order, replacement semantics,
unreadable representation, version labeling, run-level
approval/consumption/escalation/disposition events, unmatched-attribution
representation, and the complete plain-rendering grammar — is frozen with
no implementation-time ambiguity (§6, §8); the frozen SALSA-3-17
list/parser compatibility is proven structurally and empirically (§4,
§10.3); SQL request/ticket/grand-total mapping is specified with explicit
`GROUPING()` discriminators and a DTO mapping that forbids Rust re-summing
(§7); the query-observation method is defined with exact counting rules,
fixed-topology assertions, and a mandatory negative control, and its
framing algorithm was validated offline (§9); locked-file and dependency
results are clean (§10). No escalation condition fired: no frozen `runs`,
CLI, or artifact contract is altered; no schema, writer, migration, grant,
or dependency change is required; no locked path is touched.

Per the plan's acceptance criteria, this GO verdict requires separate
review and acceptance before SALSA-3-18-02 begins. Implementation members
02–05 remain blocked until that acceptance is communicated.

## 13. DoD transcript

```text
$ cd crates && cargo fmt --check
(clean — no output)

$ cargo clippy --workspace --all-targets -- -D warnings
(clean — Finished with zero warnings)

$ cargo test --workspace
(all suites ok: 611 passed; 0 failed; 94 ignored across the workspace —
ignored tests are the gated DB/infra suites)
```

(The commands were executed from this worktree at the target ref plus
this report only.)
