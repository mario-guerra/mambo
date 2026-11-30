# SALSA-3-21-02 — Target-ref drift verification for the admission-path persistence plan

**Target ref:** `092508f11667e54f52940727696730c2ab3caf8e` (branch
`build/salsa-3-21`). **Baseline ref of the merged discovery**
(`docs/reports/phase-3/SALSA-3-21-discovery.md`):
`65ee747b2281e641fc718b61a6ae74f552286483`. **Verified:** 2026-11-30.
Read-only: no production source, schema, contract, dependency, or
migration file was modified by this verification, and the live factory
database was never touched.

## 1. Drift between the baseline and target refs

`git diff --stat 65ee747..092508f` contains exactly two paths, both
documentation:

| Path | Change | Source impact |
|---|---|---|
| `docs/reports/phase-3/SALSA-3-21-discovery.md` | added (the discovery report itself) | none |
| `docs/tickets/phase-3/SALSA-3-21-persist-ticket-path.md` | one status-line edit | none |

No file under `crates/`, `contracts/`, `.lockedfiles`, `infra/`, or any
manifest/lockfile differs between the refs. Every `file:line` citation
in the merged discovery therefore refers to byte-identical content at
the target ref. The citations below were nonetheless re-read directly
from the target-ref working tree, not inferred from the empty diff.

## 2. Re-verified citations at `092508f` (drift table)

| Discovery claim (baseline) | Target-ref fact | Drift |
|---|---|---|
| `submit` entry at `crates/intake/src/lib.rs:321` | `async fn submit(&self, value: Value) -> Result<SubmissionResponse, ApiError>` at `crates/intake/src/lib.rs:321` | none |
| Plan-only lint gate at `lib.rs:367-369`, before record construction | `if matches!(request.request_type, RequestType::Plan) { lint_plan_ticket(&request.targets, &target_refs, &self.0.local_repositories)?; }` at `lib.rs:367-369`; `IntakeRecord` construction follows at `lib.rs:370-379` | none |
| Insert-before-dispatch at `lib.rs:380-387`, re-read at `:391-397`, dispatch at `:402-405` | identical, including the "durable BEFORE any dispatch" comment at `:380-382` | none |
| `lint_plan_ticket` signature and canonical `targets[0].paths[0]` resolution at `lib.rs:901-917`, returning `Result<(), ApiError>`, clone only in the lint-refusal error arm (`:935-938`) | identical; `targets.first()` refusal at `:906-908`, `paths.first()` refusal at `:909-917`, no normalization anywhere on the success path | none |
| Sole production callers: `lint_plan_ticket` called once (`lib.rs:368`); `IntakeRecord` constructed at `lib.rs:370` and `tests/postgres.rs:97` only; decoded at `store.rs:231` | grep-complete inventory at the target ref confirms exactly these sites (plus the re-export at `lib.rs:34` and type uses at `lib.rs:421`, `:1002`, `store.rs:58,96,118,214`) | none |
| `IntakeRecord` fields at `store.rs:21-35` | identical eight fields ending in `policy_decision` | none |
| `RECORD_COLUMNS` at `store.rs:89-93` | identical | none |
| INSERT SQL/binds at `store.rs:135-152`; `ON CONFLICT (request_id) DO NOTHING`; `disposition` as SQL literal | identical | none |
| `record_from_row` at `store.rs:214-240` | identical | none |
| Embedded `REGISTRY` at `crates/salsa-cli/src/migrate.rs:12-53` with `intake/0001_intake_records.sql` as the final entry (`:49-52`) | identical | none |
| `registry_contains_every_workspace_migration` enumerates `crates/*/migrations/*.sql` and asserts registry equality (`migrate.rs:439`) | identical (test body at `migrate.rs:438-481`) — registration remains mandatory | none |
| Ownership preflight before any DDL (`migrate.rs:250-291`); ALTER-only migrations add nothing to the managed set (`created_tables`, asserted for `gh/0002` and `artifact-store/0002` at `migrate.rs:483-503`) | identical | none |
| `0001` grants are table-level (`crates/intake/migrations/0001_intake_records.sql:55-58`), so an added column needs no new grant | identical; `crates/intake/migrations/` still contains only `0001_intake_records.sql` | none |
| Postgres harness: `disposable_db` applies `0001` via `include_str!` (`tests/postgres.rs:36-82`), fixture `admission_record` (`:96-109`), duplicate test (`:149`), old-shape direct INSERT pattern (`:197-208`), writer append-only test (`:220`) | identical | none |
| Lint-refusal zero-residue proof at `crates/intake/tests/lint_refusal_postgres.rs:232` with factory-database guard | identical | none |
| In-process seams: `state.0.store.find_record` is directly inspectable from unit tests (e.g. `lib.rs:1472` ff.); plan/non-plan coverage at `:1825`, `:1879`; duplicate-before-lint ordering at `:1906` | identical | none |

## 3. Locked-file and frozen-contract assessment

`.lockedfiles` at the target ref is byte-identical to the baseline.
Prospective implementation paths — `crates/intake/migrations/0002_declared_ticket_path.sql`
(new), `crates/intake/src/lib.rs`, `crates/intake/src/store.rs`,
`crates/salsa-cli/src/migrate.rs`, `crates/intake/tests/postgres.rs`,
`docs/reports/phase-3/SALSA-3-21-exit-note.md` (new) — match **no**
locked glob. `contracts/schemas/*` and `contracts/tests/*` remain
locked and require no change: `SubmissionResponse`
(`lib.rs:1002-1010`) and the status endpoint (`lib.rs:526-541`) expose
no new field, the request envelope gains no field, and `target_refs`,
evidence envelopes, OpenAPI output, and workflow ingress payloads are
untouched by the planned change.

## 4. Dependency assessment

`git diff 65ee747..092508f -- 'crates/**/Cargo.toml' crates/Cargo.lock`
is empty. sqlx `Option<String>` binding/decoding is existing workspace
capability (`find_invocation`, `store.rs:159-176`). No manifest or
lockfile change is needed.

## 5. Migration-safety assessment

The additive `ALTER TABLE intake_records ADD COLUMN declared_ticket_path
TEXT` migration remains safe at the target ref: nullable, no default,
no rewrite, no constraint, no grant (table-level grants from `0001`
cover added columns), no new managed table for the ownership preflight,
and precedent-identical to `gh/0002` and `artifact-store/0002`. The
historical-row proof (apply `0001`, insert an old-shape row, apply
`0002`, assert `NULL`) is implementable with the existing
`tests/postgres.rs` harness patterns, against disposable scratch
databases only.

## 6. Go/no-go

**GO.** Zero drift between `65ee747b` and `092508f1` in any source,
contract, locked, or dependency path. Every seam, ordering guarantee,
and convention the implementation plan relies on was re-verified at the
target ref. SALSA-3-21-01 is authorized at
`092508f11667e54f52940727696730c2ab3caf8e` with no escalation.
