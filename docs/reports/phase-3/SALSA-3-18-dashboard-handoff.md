# SALSA-3-18 → SALSA-3-19 typed-consumer contract handoff

Status: published at SALSA-3-18 implementation time (member SALSA-3-18-04).
Producer: `crates/runs` (library) as of the SALSA-3-18 implementation commit
on `build/salsa-3-18`. Consumer: the SALSA-3-19 dashboard.

This record scopes the **typed library contract** the dashboard consumes.
The authoritative definitions live in
`docs/reports/phase-3/SALSA-3-18-implementation-delta.md` §5–§8 (frozen) and
in the code itself; this handoff enumerates what SALSA-3-19 may depend on.

## 1. Binding rule: typed DTOs only — CLI text parsing is prohibited

SALSA-3-19 **must not** parse the output of `salsa runs`, `salsa runs show`,
or `salsa runs spend` (plain or `--json`). The CLI rendering grammar
(`key=value` lines, two-space continuations, `{:.2}` cost formatting,
`spend_usd=` vs `cost_usd=` token prefixes, `-` placeholders, U+FFFD
sanitization) is an operator-facing surface owned by `salsa-cli` and is
**not** an inter-service contract. The dashboard links against the `runs`
crate and calls the typed API.

## 2. Exported API surface (module paths)

All items are exported from the crate root of `crates/runs` (workspace
member `runs`), no feature flags, no `#[non_exhaustive]`:

| Item | Kind | Entry point |
|---|---|---|
| `runs::RunsStore` | struct | `RunsStore::new(sqlx::PgPool)` |
| `runs::RunsStore::list` | method | `list(&RunsFilter) -> Result<Vec<RunSummary>, RunsError>` (frozen SALSA-3-17) |
| `runs::RunsStore::show` | method | `show(&str) -> Result<Option<RunDetail>, RunsError>` — `Ok(None)` = not in the run universe |
| `runs::RunsStore::spend` | method | `spend() -> Result<SpendReport, RunsError>` |
| `runs::RunSummary` | DTO | header struct (frozen SALSA-3-17 shape, now also `Deserialize`) |
| `runs::RunDetail` | DTO | `{ summary: RunSummary, events: Vec<TimelineEvent>, spend: RunSpend }` |
| `runs::TimelineEvent` | enum DTO | internally tagged, see §3 |
| `runs::RunSpend` | DTO | `{ cost_usd: f64, input_tokens: i64, cached_input_tokens: i64, output_tokens: i64, invocations: i64 }` |
| `runs::SpendReport` | DTO | `{ groups: Vec<SpendGroup>, total: RunSpend }` |
| `runs::SpendGroup` | DTO | `{ ticket_path: String, totals: RunSpend, requests: Vec<RequestSpend> }` |
| `runs::RequestSpend` | DTO | `{ request_id: String, totals: RunSpend }` |
| `runs::EscalationDisposition` | DTO | `{ text, author, ruling, defect_digests }` |
| `runs::Queue`, `runs::SubStatus`, `runs::RunsFilter`, `runs::RunsError`, `runs::UNKNOWN` | enums/support | frozen SALSA-3-17 surface |

Every DTO above derives `Debug, Clone, PartialEq, Serialize, Deserialize`.
JSON field order equals Rust declaration order (no `serde(rename)` except
the `TimelineEvent` tag). The `--json` CLI output is exactly
`serde_json::to_string` of these DTOs, so a dashboard that round-trips the
same types stays byte-compatible by construction — but the supported
integration is the Rust types, not the serialized text.

## 3. `TimelineEvent` enum semantics

Internally tagged: `#[serde(tag = "kind", rename_all = "kebab-case")]`.
Seven variants (JSON `kind` values):

| `kind` | Meaning | `at` derivation |
|---|---|---|
| `stage` | latest content for a `stage_id` after append-history replacement across records | `started_at` |
| `approval` | approvals-ledger row | `granted_at` |
| `consumption` | v2 `consumptions[]` narration entry (deduplicated on full equality) | `consumed_at` |
| `escalation` | latest parseable record's `outcome.escalation` | max `ended_at` of that record's own stages, else `last_activity_at` |
| `disposition` | v2 `outcome.disposition` resolution (latest parseable record) | `last_activity_at` |
| `unreadable-record` | evidence record whose envelope fails validation | running max of record-derived `at`s from lower-`seq` records, else `first_activity_at` |
| `unattributed-stage-spend` | attribution rows whose `stage_id` matches no envelope stage | `last_activity_at` |

Dashboard-relevant guarantees:

- **Ordering (frozen §6.4):** `RunDetail.events` is sorted ascending by
  `(at, kind-rank, stable-id)` with ranks stage=0, approval=1,
  consumption=2, escalation=3, disposition=4, unreadable-record=5,
  unattributed-stage-spend=6. Consumers must preserve library order and
  never re-sort.
- **Stage replacement:** one event per `stage_id`; a later record carrying
  the same `stage_id` replaces the entire stage content. `schema_version`
  on each stage event labels the *record* the surviving content came from
  (`evidence-envelope.v0|v1|v2`); v0 `artifacts` are legacy free text, v1/v2
  artifacts are `sha256:` digests usable with `salsa artifact get`.
- **Spend attachment:** `TimelineEvent::Stage.spend` is `Option<RunSpend>`
  — `None` means *no attribution rows*, never a fabricated zero row.
- **Unreadable records degrade, never error:** `show` returns them as
  events; the dashboard should render, not crash.
- **Unknown bucket:** `ticket_path`/`workflow_type`/`risk_tier` fall back
  to `runs::UNKNOWN` (`"unknown"`). In `SpendReport`, requests with NULL,
  empty-string, or missing intake `declared_ticket_path` (or a schema
  generation without the column) group under `UNKNOWN`; that group sorts
  **last**, all other groups ascending by `ticket_path`, requests ascending
  by `request_id` within each group. No attribution row is ever dropped.

## 4. Numeric contract

All totals (`RunSpend` at stage, request, ticket, and grand level) are
**PostgreSQL-produced** (GROUPING SETS aggregates). Rust never re-sums
`f64` group members, and the dashboard must not either: render the provided
totals verbatim. `cost_usd` is `f64` (database `float8`); token counts and
`invocations` are `i64`. `RunSpend::zero()` is exported for defaults.

## 5. Header reuse

`RunDetail.summary` is byte-identical (same struct, same classification
pipeline) to the corresponding `RunsStore::list` entry — a dashboard can
join `list()` and `show()` results without reconciliation logic.

## 6. Compile-time requirements discovered at the target ref

- Dependency: `runs = { path = "../runs" }` (workspace-internal); no
  features, no re-exported sqlx types in the DTOs themselves other than the
  pool handed to `RunsStore::new`.
- Runtime: a `sqlx::PgPool` connected as the read-only factory reader or
  writer role; `show`/`spend` issue only SELECTs (unit-test-enforced).
- No visibility or versioning obstacles found: all DTOs/fields are `pub`.

## 7. Incompatibility protocol

If SALSA-3-19 cannot consume this contract without a frozen-contract
change, a new migration, or scope broadening, that is an **escalation**
(`docs/reports/phase-3/escalations.md`) — not an informal SALSA-3-18
change.
