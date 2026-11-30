# SALSA-3-17 discovery: runs read model and `salsa runs` index

Sub-ticket SALSA-3-17-01 (discovery only). This report establishes the
source-verified facts required to implement the parent ticket
`docs/tickets/phase-3/SALSA-3-17-runs-index.md` — a reusable, read-only
typed runs read model plus a `salsa runs` CLI verb — without writing any
production code. Every assertion below carries a `file:line` citation
verified against the worktree at commit `e74d37d`. Facts listed under the
parent ticket's "Verified facts" section were treated as hypotheses and
re-confirmed (or refuted — see §11) from source.

Line references use `path:line` or `path:start–end`.

---

## 1. Ownership boundary: where the read model lives

### 1.1 Candidate survey

Workspace members (`crates/Cargo.toml:2–19`, resolver `"3"`): contracts,
intake, policy, orchestration, stage-runner, context-snapshot,
model-gateway, gh, evidence, consistency, artifact-store, approvals,
identity, salsa-cli, sandbox.

| Candidate | Why rejected / accepted |
| --- | --- |
| `crates/evidence` | Owns the chain store and `evidence_records` reads (`crates/evidence/src/lib.rs:415–433`). Its deps are contracts, sqlx, serde_json, sha2, tokio (`crates/evidence/Cargo.toml`) — it has **no** dependency on intake or approvals. A runs read model must read `intake_records` and `approvals`; hosting it here would make the narrow chain-authority crate reach into tables owned by other crates. Rejected. |
| `crates/intake` | Owns `intake_records` but is an axum service crate (`crates/intake/Cargo.toml`); pulling it into salsa-cli for a read model drags a server dependency into the CLI. Rejected. |
| `crates/approvals` | Owns only approval rows (`crates/approvals/src/lib.rs:375–387` `for_request`); same cross-ownership problem in the other direction. Rejected. |
| `crates/salsa-cli` | Binary crate. The existing per-command envelope parsing (`LatestEnvelope`, `crates/salsa-cli/src/main.rs:890–995`) lives here and is **not importable** by SALSA-3-18/3-19/3-20 — this is precisely the defect the parent ticket's library requirement fixes (ticket §2, §3.1). Rejected as the seam. |
| **New workspace crate `crates/runs`** | **Accepted.** See §1.2. |

### 1.2 Recommendation: new workspace crate `crates/runs`

The parent ticket permits "a new workspace crate or a module in an
existing read-side crate — the implementation plan decides"
(`docs/tickets/phase-3/SALSA-3-17-runs-index.md`, Permitted changes).
A new crate is the only option that keeps dependency direction clean:

- `runs → contracts` (envelope types, `OutcomeStatus`,
  `EvidenceSchemaVersionProbe` — `crates/contracts/src/lib.rs:596`),
- `runs → evidence` (reuse `validate_declared`,
  `crates/evidence/src/lib.rs:632–638`, whose doc comment already names
  read-side consumers such as `salsa escalation list` as intended users),
- `runs → approvals` (reuse `ApprovalStore::for_request`,
  `crates/approvals/src/lib.rs:375–387`, rather than re-writing SQL
  against a table the approvals crate owns),
- `runs → sqlx/serde/serde_json/uuid/chrono` — all already in the
  workspace dependency set (`crates/salsa-cli/Cargo.toml` deps list).

No existing crate gains a new upstream edge; salsa-cli adds one edge
`salsa-cli → runs` alongside its existing contracts/evidence/approvals
edges. SALSA-3-18/3-19/3-20 consume `runs` as a library, never CLI text
(ticket §2 "reusable"; SCOPE §W3, `docs/tickets/phase-3/SCOPE.md:171–190`).

**No new external dependencies are required.** Manifest changes are
listed in §10 and are not made by this sub-ticket.

### 1.3 Anticipated imports and their definition sites

| Import | Defined / exported at |
| --- | --- |
| `evidence::validate_declared(bytes) -> Result<String, EvidenceError>` | `crates/evidence/src/lib.rs:632–638` (public; dispatches by declared version, `:603–628`) |
| `evidence::EvidenceError` | `crates/evidence/src/lib.rs` error enum (public, used by salsa-cli already) |
| `contracts::{EvidenceSchemaVersionProbe}` | `crates/contracts/src/lib.rs:596` |
| `contracts::{EvidenceEnvelope (v0)}` | `crates/contracts/src/lib.rs:567` (v0 has **no** `request_type` field) |
| `contracts::{EvidenceEnvelopeV1, EvidenceRequestTypeV1}` | `crates/contracts/src/lib.rs:639, 623–626` (`plan`, `execute`) |
| `contracts::{EvidenceEnvelopeV2}` | `crates/contracts/src/lib.rs:805` (optional `consumptions`, `:825`) |
| `contracts::OutcomeStatus` | `crates/contracts/src/lib.rs:361–367` (`pending`, `accepted`, `rejected`, `abandoned`, `escalated`) |
| `contracts::RiskTier` | `crates/contracts/src/lib.rs:54` |
| `approvals::ApprovalStore::for_request` | `crates/approvals/src/lib.rs:375–387` |
| `sqlx::PgPool` + row mapping precedent | `crates/evidence/src/lib.rs:1425` (`record_from_row`) |
| CLI wiring precedent | `crates/salsa-cli/src/main.rs:77–191` (Command enum), `:336–424` (dispatch) |

Prospective call sites: a new `crates/salsa-cli/src/runs.rs` command
module (mirroring `kill.rs` module organization) invoked from the
`Command` match in `main()`.

---

## 2. Schema facts: the three relations

### 2.1 `evidence_records`

Source: `crates/evidence/migrations/0001_evidence_store.sql:12–21`.

| Column | SQL type | Constraints |
| --- | --- | --- |
| `seq` | `BIGINT` | `UNIQUE NOT NULL CHECK (seq > 0)` (`:13`) |
| `request_id` | `UUID` | `NOT NULL` (`:14`) |
| `prev_record_hash` | `CHAR(64)` | hex-checked (`:15`) |
| `record_hash` | `CHAR(64)` | hex-checked (`:16`) |
| `envelope` | `BYTEA` | `NOT NULL` (`:17`) — raw envelope JSON bytes |
| `inserted_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT clock_timestamp()` (`:18`) — ledger time, set at insert |

Index: `evidence_records_request_id_idx ON evidence_records (request_id)`
(`:21`) — the per-run grouping the index query needs is already indexed.

The Rust `EvidenceRecord` struct (`crates/evidence/src/lib.rs:18–24`)
exposes `seq`, `request_id: String`, hashes, and `envelope: Vec<u8>` —
**it does not expose `inserted_at`**. The read model therefore needs its
own read-only SQL (e.g. `min(inserted_at)`, `max(inserted_at)`,
`count(*)`, `max(seq)` grouped by `request_id`) rather than reusing
`get_by_request_id` per run. `request_id` is selected as `request_id::text`
(`crates/evidence/src/lib.rs:424, 437`), so UUID↔text conversion precedent
exists on the read path.

### 2.2 `intake_records`

Source: `crates/intake/migrations/0001_intake_records.sql:19–39`.

| Column | SQL type | Constraints |
| --- | --- | --- |
| `request_id` | `UUID` | `PRIMARY KEY` (`:20`) |
| `ticket_digest` | `TEXT` | `CHECK (~ '^sha256:[0-9a-f]{64}$')` (`:21`) |
| `requester_principal` | `TEXT` | `NOT NULL CHECK (<> '')` (`:22`) |
| `submitted_at` | `TIMESTAMPTZ` | `NOT NULL` — requester-claimed time (comment `:23`) |
| `risk_tier` | `TEXT` | `CHECK (IN ('T0','T1','T2','T3'))` (`:25`) |
| `target_refs` | `JSONB` | `NOT NULL` — **"repo@sha pins resolved at first admission, as a JSON array of strings"** (comment `:26–27`) |
| `policy_rule` | `TEXT` | `NOT NULL CHECK (<> '')` (`:29`) |
| `policy_decision` | `TEXT` | `CHECK (IN ('auto-proceed','sampled-review','human-approval-required','denied','escalated'))` (`:30–35`) |
| `disposition` | `TEXT` | `CHECK (disposition = 'admitted')` (`:37`; refusal values arrive with SALSA-3-11's later migration per comment `:36`) |
| `admitted_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT clock_timestamp()` (`:38`) — ledger time |

Companion table `intake_dispatches` (same migration): `request_id UUID
PRIMARY KEY REFERENCES intake_records`, `invocation_id`.

Store write path confirming `target_refs` content: the record is built
from `pin_targets` output (`crates/intake/src/lib.rs:362–378`; pin
resolution at `:851–893` producing `"repo@sha"` strings), persisted via
`crates/intake/src/store.rs` (comment `:30–33` restating the pins-only
contract). Runs admitted before SALSA-3-12 have **no** `intake_records`
row (the table postdates them).

### 2.3 `approvals`

Source: `crates/approvals/migrations/0001_approvals.sql:1–15`.

| Column | SQL type | Constraints |
| --- | --- | --- |
| `approval_id` | `UUID` | `PRIMARY KEY` (`:2`) |
| `request_id` | `UUID` | `NOT NULL` (`:3`) |
| `gate` | `TEXT` | `NOT NULL` (`:4`) |
| `approved_digest` | `TEXT` | `CHECK (~ '^sha256:[0-9a-f]{64}$')` (`:5–6`) |
| `approver` | `TEXT` | `NOT NULL` (`:7`) |
| `state` | `TEXT` | `DEFAULT 'reserved' CHECK (IN ('reserved','consumed','revoked'))` (`:8–9`) |
| `consumer_key` | `TEXT` | nullable (`:10`) |
| `state_changed_by` | `TEXT` | nullable (`:11`) |
| `granted_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT now()` (`:12`) |
| `state_changed_at` | `TIMESTAMPTZ` | nullable (`:13`) |
| table CHECK | | `(state = 'reserved') = (consumer_key IS NULL AND state_changed_by IS NULL)` (`:14`) |

The only production reserve call site is `salsa approve plan`
(`crates/salsa-cli/src/main.rs:1580`), gate `PLAN_APPROVAL_GATE =
"happy-gate"` (`:862–863`).

### 2.4 Single-connection topology

All three relations live in one database: the migration REGISTRY
(`crates/salsa-cli/src/migrate.rs:12–55`) applies all ten migrations —
evidence, model-gateway ×2, artifact-store ×2, approvals, orchestration,
gh ×2, intake — against the single `FACTORY_MIGRATE_DATABASE_URL`
target. Every CLI read command connects with
`FACTORY_WRITER_DATABASE_URL` (`crates/salsa-cli/src/main.rs:61,
426–428`), and each migration grants at least `SELECT` to
`factory_writer` (`crates/evidence/migrations/0001_evidence_store.sql`
grants; `crates/approvals/migrations/0001_approvals.sql:17–20`; intake
migration grants). **One `PgPool` on the writer URL can query all three
tables and join on `request_id` (UUID in all three).**

---

## 3. Envelope parsing and validation path

### 3.1 The verified parser

`evidence::validate_declared(envelope_bytes) -> Result<String, EvidenceError>`
(`crates/evidence/src/lib.rs:632–638`) is the public fail-closed entry
point; it probes the declared `schema_version` and dispatches to the
v0/v1/v2 validators (`:603–628`). Its doc comment explicitly names
read-side consumers (e.g. `salsa escalation list`) as intended users.
The frozen schema `contracts/schemas/evidence-envelope.v2.schema.json`
defines `outcome.status` as the enum
`pending|accepted|rejected|abandoned|escalated`, requires `escalation`
iff `status = "escalated"`, and sets `additionalProperties: false`
throughout. **The schema is frozen; the read model conforms to it, never
the reverse.**

### 3.2 Version-dispatched typed access

`crates/salsa-cli/src/main.rs:890–995` contains a CLI-local
`LatestEnvelope` enum `{V0, V1, V2}` with `parse` (`:897`, probes the
declared version — never guesses), `outcome_status()` (`:920`),
`escalation_diagnosis()` (`:939`), plus approvals/plan-digest accessors.
This is the shape the library must generalize; today it is unreachable
from other crates because it lives in the binary.

Field representation per version:

- **workflow type**: v1/v2 carry `request_type: EvidenceRequestTypeV1`
  (`crates/contracts/src/lib.rs:642, 808`; enum `plan|execute` at
  `:623–626`). v0 has no `request_type` field (`:567` struct) — v0 ⇒
  `plan`, the precedent already encoded at
  `crates/evidence/src/lib.rs:1050`.
- **stages**: `StageRecordV1` (`crates/contracts/src/lib.rs:664`;
  `started_at`/`ended_at` `:678–679`); inputs/artifacts are digests only.
- **outcome.status**: `OutcomeStatus` string enum
  (`crates/contracts/src/lib.rs:361–367`).
- **request_id**: envelope `provenance.request_id`; authoritative copy is
  the `evidence_records.request_id` column.
- **consumptions** (v2 only): optional array
  (`crates/contracts/src/lib.rs:825`; `EvidenceConsumptionV2` `:840`).

### 3.3 Latest-record ordering key and tie rule

`get_by_request_id` orders by `seq` (`crates/evidence/src/lib.rs:415–433`,
`ORDER BY seq`). `seq` is `BIGINT UNIQUE` (`0001_evidence_store.sql:13`)
and allocated under a global `chain_head` row lock
(`crates/evidence/src/lib.rs:1327` `lock_chain_head`, `:1340`
`insert_chained_record`), so **latest = `max(seq)` per `request_id`, and
ties are impossible by constraint**. `inserted_at` is not needed for
ordering (and `clock_timestamp()` would not be tie-safe); it serves only
as first/last-activity display data.

### 3.4 How malformed envelopes arise and must surface

Every append path validates before insert (`append`
`crates/evidence/src/lib.rs:150`; `append_idempotent` `:164–191`), so
in-band malformation is prevented at write time. Unreadable bytes can
still occur via: (a) a future/retired `schema_version` the current
validator does not dispatch, (b) direct DB manipulation/corruption, (c)
validator evolution. Read-side precedent: `pending_escalations`
(`crates/salsa-cli/src/main.rs:1769–1818`) **fails the whole command** on
one malformed record. The parent ticket (§3.5) requires the opposite for
`salsa runs`: a run whose latest record fails `validate_declared` is
reported with status `unreadable`, grouped under the escalated queue, and
the command continues. The implementation must not reuse the fail-closed
scan loop verbatim.

---

## 4. Lifecycle: every verified writer of `outcome.status`

Exhaustive append-site survey (grep over `append`/`append_idempotent`/
`append_consumption` call sites):

| # | Writer | Record shape | Status | Citation |
| --- | --- | --- | --- | --- |
| 1 | `PlanWorkflow` terminal (sole planning append; one record per plan run at terminal) | v0, stages populated | `pending` (converged, `crates/orchestration/src/workflow.rs:1045–1052`, set at `:343`); `escalated` (gate exhaustion, `:1053–1073`, synthesized defect if empty); `abandoned` (stage failure/budget, `:300–305`) | append at `crates/orchestration/src/lib.rs:149–204` (service `:86–87`, append at `:195`) |
| 2 | `salsa approve plan` grant | v2, approvals[] populated | `accepted` | `crates/salsa-cli/src/main.rs:1443` (command), `:1503–1601` (reserve `:1580`, grant envelope `:1384–1404`) |
| 3 | `salsa approve` revocation | v2, escalation present | `escalated` | `crates/salsa-cli/src/main.rs:1417–1441` (revocation envelope) |
| 4 | Execution-dispatch consumption narration — appended to the **planning** request's chain | v2, `stages: []`, `consumptions: [entry]` | `pending` | `crates/orchestration/src/consumption.rs:100–148` (target chain `:137–140`); envelope built at `crates/evidence/src/lib.rs:1036–1105` (status `:1097–1099`) |
| 5 | `ExecutionWorkflow` terminal — on the execution's **own** `request_id` (distinct from `planning_request_id`, `crates/orchestration/src/execution/mod.rs:39–60`) | v2 | `accepted` (`crates/orchestration/src/execution/machine.rs:525`) or `escalated` (`:537`) | appended once via `crates/orchestration/src/execution/engine.rs:483` |
| 6 | `salsa kill` | v2 | `abandoned` | `crates/salsa-cli/src/kill.rs:496` (no-op if already terminal, `:276`) |
| 7 | `salsa escalation resolve` disposition resolution | v2, `outcome.disposition` set | `accepted` or `rejected` | `crates/evidence/src/lib.rs:209` (`append_disposition_resolution`) |

Two structural consequences the implementation must respect:

- **A planning run mid-flight has zero evidence rows** (writer #1 appends
  only at terminal). The parent ticket scopes the index to "distinct
  request_id in evidence_records" (AC1), so in-flight *planning* runs are
  invisible to `salsa runs`. The only observable "in flight" state is a
  dispatched execution (writer #4 narration latest on the planning chain,
  or an execution request with no terminal yet — which also has zero
  rows until terminal, writer #5 appending once). Documented, not
  worked around (see escalation E3, §11).
- Execution admission requires the planning terminal to be the chain's
  **first** record with status `pending`
  (`crates/orchestration/src/execution/admission.rs:234–248`,
  `validate_planning_terminal`).

---

## 5. Queue decision table

Decision inputs, all source-verified: (a) latest record per `request_id`
= `max(seq)` (§3.3); (b) `validate_declared` outcome (§3.1); (c) parsed
`outcome.status`; (d) latest-record shape (`consumptions` non-empty vs
`stages` non-empty); (e) `approvals` rows for the request (§2.3).

| Latest record state | Queue | Sub-status | Basis |
| --- | --- | --- | --- |
| `validate_declared` fails | **escalated** | `unreadable` | Ticket §3.5 mandate; parser §3.1 |
| `status = escalated` | **escalated** | `escalation.gate` value (schema-required when escalated) | writers #1/#3/#5; v2 schema `escalation` requirement |
| `status = abandoned` | **terminal** | `abandoned` | writers #1/#6 |
| `status = rejected` | **terminal** | `rejected` | writer #7 only |
| `status = pending`, latest record has `consumptions` (narration shape: `stages: []`, `consumptions: [..]`, `crates/evidence/src/lib.rs:1088–1099`) | **in-flight** | `execution-dispatched` | writer #4 |
| `status = pending`, latest record has populated `stages` and no `consumptions` (planning terminal shape, writer #1) | **awaiting-ratification** | `converged` | writer #1 `pending()`; corroborated by absence of approvals rows / grant record |
| `status = accepted`, record carries `request_type = execute` (v2) | **terminal** | `completed` | writer #5 |
| `status = accepted`, record is a grant (approvals[] populated, plan chain, writer #2) | **UNRESOLVED — see E2** | — | source defines no queue name for "ratified, execution not yet dispatched" |
| `status = accepted`, record is a disposition resolution (`outcome.disposition` set, writer #7) | **UNRESOLVED — see E2** | — | same gap: resolved escalation awaiting re-grant |

Corroborating signal available in the same database: `approvals.state`
for the request (`reserved` = ratified, `consumed` = dispatched,
`revoked` = revoked; §2.3). The implementation plan may use record shape
as primary and approvals state as cross-check, or vice versa — both are
cited above; choosing is an implementation-plan decision, not a
discovery invention.

**Missing intake row** (any queue): run predates SALSA-3-12 ⇒ intake-
derived fields fall back per §6.3; queue assignment is unaffected
(queue derives from evidence/approvals only).

Everything in this table except the two UNRESOLVED rows follows
mechanically from the writer survey in §4. The UNRESOLVED rows are
escalated (E2, §11) rather than invented.

---

## 6. `target_refs`, ticket path, and the fallback matrix

### 6.1 `target_refs` end-to-end trace

1. Request contract: the request envelope's `targets[]` carries
   requester-declared `repo` + `paths` (frozen request schema;
   consumed at `crates/intake/src/lib.rs:851–893` where `pin_targets`
   resolves each target to a `"repo@sha"` string).
2. Intake persistence: the pinned strings — **and only the pinned
   strings** — are stored as the `intake_records.target_refs` JSONB
   array (`crates/intake/src/lib.rs:362–378`;
   `crates/intake/migrations/0001_intake_records.sql:26–28`;
   `crates/intake/src/store.rs:30–33`;
   `docs/reports/phase-3/SALSA-3-12-design.md:32` "pinned repo@sha
   array").
3. Evidence provenance: envelopes carry the same pins in the optional
   `provenance.target_refs` (`crates/contracts/src/lib.rs:397–406`;
   schema description "repo@sha pins at intake").

### 6.2 Ticket path: not derivable — escalated

**The declared ticket path (`targets[0].paths[0]` of the request
envelope) is not durably persisted anywhere.** It is not in
`intake_records` (pins only, §6.1), not in evidence envelopes (pins and
digests only), and the request envelope itself is never stored. The
parent ticket's Verified-facts bullet claiming `target_refs` "carries
the declared ticket path" is **contradicted by source**. The closest
derivable artifact is the parent-ticket *identifier* (not path)
reconstructed from the decomposition preamble via the tickets-stage
artifact in CAS (`crates/orchestration/src/workflow.rs:587–605`,
`parent_ticket_identifier`, mirroring the `targets[0].paths[0]` stem
derivation; `crates/orchestration/src/execution/tickets.rs:69`
`select_member`) — available only for runs that reached the tickets
stage, and requiring artifact-store access the read model otherwise
does not need. AC1's "ticket path populated for every post-SALSA-3-12
admission" is therefore unsatisfiable from source as written.
**Escalation E1 (§11); no derivation rule is invented here.**

### 6.3 Fallback matrix for every output field

| Field | Primary source | Fallback | Terminal fallback |
| --- | --- | --- | --- |
| `request_id` | `evidence_records.request_id` (always present) | — | — |
| workflow type | latest parseable envelope `request_type` (v1/v2); v0 ⇒ `plan` (`crates/evidence/src/lib.rs:1050` precedent) | — | `unknown` (latest unreadable) |
| ticket path | **E1 — undefined** | missing intake row (pre-SALSA-3-12) ⇒ `unknown` (ticket mandate) | `unknown` |
| risk tier | latest parseable envelope `policy.risk_tier` (required in all versions) | `intake_records.risk_tier` (`0001_intake_records.sql:25`) | `unknown` (unreadable + no intake row) |
| status / queue | §5 decision table | — | `unreadable` → escalated queue |
| first activity | `min(inserted_at)` per request (`0001_evidence_store.sql:18`) | — | — |
| last activity | `max(inserted_at)` per request | — | — |
| record count | `count(*)` per request | — | — |
| requester | `intake_records.requester_principal` (`:22`) | — | `unknown` (no intake row) |
| admitted at | `intake_records.admitted_at` (`:38`) | — | absent/`unknown` |
| target pins | `intake_records.target_refs`; else latest envelope `provenance.target_refs` (optional) | — | empty |

---

## 7. CLI conventions (from `crates/salsa-cli/src/main.rs`)

- **Wiring**: `#[derive(Parser)] struct Cli` (`:70–75`), `enum Command`
  (`:77–191`), dispatch match in `main()` (`:336–424`). Enumerated flag
  values use `clap::ValueEnum` (precedent `:277–292`), which yields
  clap's usage error + exit 2 on invalid values.
- **Database URL**: `database_url()` (`:426–428`) reads
  `FACTORY_WRITER_DATABASE_URL` (`DATABASE_URL_ENV`, `:61`); missing var
  ⇒ stderr message + `ExitCode::FAILURE` (precedent
  `escalation_list_command`, `:1820–1827`).
- **Async**: per-command `tokio` runtime + `block_on`
  (`:1828–1846`).
- **`--json`**: per-subcommand bool flag; output is a serde `Serialize`
  struct where "Serde field order is the stable JSON key order"
  (`PendingEscalation` `:1726–1733`, wrapper `:1736–1739`); byte-stable
  JSON asserted in-test (`:6189–6199`). JSON to stdout via `println!`.
- **Human output**: one line per entry, `key=value` pairs
  (`:1853–1864`). No table-grid precedent exists anywhere in the binary;
  the ticket's "plain formatting" (§6) is satisfied by either aligned
  columns or the key=value precedent — implementation-plan choice.
- **Errors/exit codes**: data → stdout; errors → `eprintln!` +
  `ExitCode::FAILURE`; `NOT_FOUND_EXIT_CODE = 2` for missing request ids
  (`:68`, used at `:833–836`). Empty result set prints nothing and exits
  0 (escalation-list loop over an empty vec).
- **Closest full precedent**: `escalation_list_command` (`:1820–1878`):
  env check → runtime → pool connect → read-only derivation → JSON or
  lines → exit code. Note the fail-closed divergence documented in §3.4.
- **Test organization**: in-file `#[cfg(test)]` unit tests plus
  real-binary integration tests in `crates/salsa-cli/tests/`
  (`plan_lint_cli.rs`, `ticket_lint_cli.rs`).

---

## 8. Test strategy

### 8.1 Scratch-database harness (normative: `crates/README.md`, "Database-backed tests")

Reference implementations: `crates/model-gateway/tests/ledger_postgres.rs`
(the richer one — factory-name refusal `ensure_not_factory` `:33` with an
**ungated** regression test `:196–198`; unique DB name
`salsa_model_gateway_{pid}_{uuid}` `:47`; create `:129`; `include_str!`
migration `:138–139`; `DROP ... WITH (FORCE)` `:156`; `pg_database`
zero-residue assertion `:161–165`; marker
`#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]`
`:233`) and `crates/gh/tests/credential_store.rs` (env vars `:41, 51,
61`; unique name `:35–38`; create with `OWNER factory_migrate` `:46`;
migration `:56`; drop `:78`; `#[ignore]` `:103`).

Binding rules for the new `crates/runs/tests/` harness: unique scratch DB
per test from `SALSA_TEST_ADMIN_DATABASE_URL`; migrate via
`SALSA_TEST_MIGRATE_DATABASE_URL`; exercise via
`SALSA_TEST_WRITER_DATABASE_URL`; refuse any database named `factory`
**before** connecting (with an ungated unit regression); `include_str!`
of migration SQL permitted only against scratch DBs; drop + zero-residue
assert; the exact `#[ignore = ...]` marker string above. The runs
harness must apply **three** migrations (evidence, intake, approvals) to
one scratch DB — exactly mirroring the REGISTRY colocation (§2.4).

### 8.2 Fixture plan (all four queues + unreadable)

Fixtures are appended through the real store APIs (`append` /
`append_idempotent` / `append_consumption`) where possible so chain
hashes stay valid; the unreadable case is inserted by direct SQL into the
scratch DB only (tests may do this; production code never writes).
Envelope templates exist in `crates/evidence` tests (e.g.
`crates/evidence/src/lib.rs` test envelope builders and
`crates/evidence/tests/` fixtures).

| Queue under test | Fixture |
| --- | --- |
| awaiting-ratification | v0 planning terminal, `pending`, populated stages (writer #1 shape) |
| in-flight | planning terminal + grant + v2 narration (`stages: []`, `consumptions`) latest; approvals row `consumed` |
| escalated | v0/v1 terminal with `escalated` + escalation block; plus revocation variant |
| escalated / `unreadable` | row with `envelope = 'not json'::bytea` via scratch-DB SQL |
| terminal | v2 `abandoned` (kill shape); v2 execute `accepted`; v2 disposition `rejected` |
| fallbacks | run with no `intake_records` row (requester/ticket `unknown`); run with intake row (fields populated) |

### 8.3 Deterministic no-write regression check

Design (no DB, no network, deterministic): a unit test in the new crate
reads its own production sources via `env!("CARGO_MANIFEST_DIR")`
(`src/*.rs` of `crates/runs` plus the new `crates/salsa-cli/src/runs.rs`),
extracts only the contents of string literals from non-test code, and
fails if any literal contains a SQL write/DDL verb
(`INSERT|UPDATE|DELETE|DROP|ALTER|CREATE|GRANT|REVOKE|TRUNCATE` as
statement-leading words). Scanning only string literals avoids false
positives from comments and identifiers; excluding `#[cfg(test)]` blocks
and `tests/` keeps scratch-DB fixture SQL legal. This complements (not
replaces) code review and the read-only grants already enforced for
`factory_writer` on `chain_head`-protected paths.

---

## 9. Acceptance-test matrix (parent ticket AC → evidence)

| AC | Requirement | Evidence the implementation must produce |
| --- | --- | --- |
| AC1 | Index lists every distinct `request_id` in `evidence_records` with typed fields | Scratch-DB test seeding ≥4 runs across queues; assert every seeded id appears exactly once with workflow type, risk tier, counts, timestamps. Ticket-path population per AC1 wording is blocked on **E1**. |
| AC2 | Correct queue for each state combination | One test per row of the §5 decision table, including both `pending` shapes and approvals-state corroboration; UNRESOLVED rows blocked on **E2**. |
| AC3 | Unreadable latest envelope ⇒ `unreadable`, grouped escalated, command still succeeds | Fixture §8.2 row 4; assert exit 0 and the other runs still listed. |
| AC4 | Missing intake row ⇒ documented fallbacks, no error | Fixture §8.2 fallback rows; assert `unknown` values per §6.3. |
| AC5 | `--json` stable field order + human output; exit codes per §7 | Byte-stable JSON assertion (precedent `main.rs:6189–6199`); real-binary test in `crates/salsa-cli/tests/`. |
| AC6 | Read model is a reusable library consumed by the CLI (no logic trapped in the binary) | `crates/runs` public API exercised directly by its own tests; salsa-cli module is a thin adapter; SALSA-3-18/19/20 import path demonstrated by the crate boundary itself. |

---

## 10. Prospective modified files and `.lockedfiles` audit

`.lockedfiles` globs (file read in full): `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
`.gitignore`, `AGENTS.md`.

| Prospective path (implementation) | New/modified | Matches a locked glob? |
| --- | --- | --- |
| `crates/runs/Cargo.toml` | new | no |
| `crates/runs/src/lib.rs` | new | no |
| `crates/runs/tests/runs_postgres.rs` | new | no |
| `crates/Cargo.toml` (workspace members += `runs`) | modified | no |
| `crates/Cargo.lock` | modified | no |
| `crates/salsa-cli/Cargo.toml` (dep += `runs`) | modified | no |
| `crates/salsa-cli/src/main.rs` (subcommand wiring) | modified | no |
| `crates/salsa-cli/src/runs.rs` | new | no |
| `crates/salsa-cli/tests/` (CLI test) | new file | no |
| `docs/reports/phase-3/SALSA-3-17-exit-note.md` | new | no (reports path is the writable docs path) |
| **This report** `docs/reports/phase-3/SALSA-3-17-discovery.md` | new | no |

No migrations, no `contracts/schemas/*`, no `contracts/tests/*`, no
locked path is touched by this discovery or by the prospective
implementation. `contracts/schemas/evidence-envelope.v2.schema.json` is
cited read-only throughout.

---

## 11. Escalations (decisions required before/at implementation)

- **E1 — ticket path is not persisted (parent-ticket fact refuted).**
  `intake_records.target_refs` stores `repo@sha` pins only
  (§6.1–§6.2 citations); no store holds the declared ticket path. AC1's
  "ticket path populated for every post-SALSA-3-12 admission" cannot be
  satisfied from source. Options (decision owner: architect/operator):
  (a) relax AC1 to the target pin or to the derivable parent-ticket
  identifier (tickets-stage runs only, `workflow.rs:587–605`), (b) a
  future intake migration persisting declared paths (out of SALSA-3-17
  scope: "no migrations"), (c) report `unknown` universally. This report
  invents none of them.
- **E2 — no queue is defined for "ratified / resolution-accepted, not
  yet dispatched".** Latest = grant `accepted` (writer #2) or
  disposition-resolution `accepted` (writer #7) matches neither
  "terminal" nor any other queue name defined in ticket/SCOPE. Needs a
  ruling (e.g. in-flight sub-status `ratified`, or a terminal
  sub-status) before the decision table can be closed.
- **E3 — in-flight planning runs are invisible.** Planning appends only
  at terminal (writer #1), so an admitted, still-planning run has zero
  evidence rows and is absent from an evidence_records-driven index
  (AC1's own framing). `intake_records` rows without evidence rows are a
  source-backed detection signal if the parent ticket's scope is ever
  widened; flagged, not implemented.

No conflict with `.lockedfiles` or frozen schemas arose during this
discovery; nothing in the prospective plan requires touching either.

---

## 12. Verdict

The implementation is buildable as a new read-only workspace crate
`crates/runs` (library seam for SALSA-3-18/19/20) plus a thin
`salsa runs` CLI adapter, with zero new external dependencies, one
`PgPool` over the colocated database, `max(seq)` latest-record
selection, `validate_declared` fail-soft parsing, the §5 decision table,
the §6.3 fallback matrix, and the §8 scratch-DB + no-write test plan.
Three escalations (E1 ticket path, E2 ratified-queue naming, E3
mid-planning invisibility) must be ruled on; E1 blocks the literal
wording of AC1, E2 blocks two decision-table rows, E3 is a documented
scope boundary. All other parent-ticket acceptance criteria are fully
grounded in the citations above.
