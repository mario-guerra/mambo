# SALSA-3-17 — Runs read model and `salsa runs` index

**Sprint:** 3 / W3 · **Priority:** P0 · **Effort:** M · **Status:**
PLANNED (discovery merged f14352e; implementation re-plan pending)

**Depends on:** none (W1 complete; reads stores created by SALSA-2-03,
SALSA-2-05, SALSA-3-12). Touches `crates/**` (a new read-model library
and `crates/salsa-cli`) and `docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md §W3` — "every evidence verb today takes a
request ID as input, but nothing surfaces request IDs to the operator —
discovery currently requires raw psql against `evidence_records`. The
dashboard's first deliverable is therefore a browsable runs index."

## 1. Why

The operator cannot answer "what has the factory done, and what is it
doing right now?" without hand-written SQL. Every CLI verb
(`salsa evidence`, `salsa ratify`, `salsa artifact get`) requires a
request ID the operator must already know. This is the single largest
usability gap left after W1 and it blocks everything else in W3: the
timeline view, the dashboard, queue views, and queue-depth alerting all
need one trustworthy answer to "what runs exist and what state is each
in?" computed in exactly one place.

## 2. Verified facts (verified live 2026-11-30)

- `evidence_records` columns: `seq`, `request_id` (uuid),
  `prev_record_hash`, `record_hash`, `envelope` (bytea, JSON evidence
  envelope per `contracts/schemas/evidence-envelope.v2.schema.json`),
  `inserted_at`; indexed by `request_id`.
- The latest envelope for a run carries `outcome.status`; observed
  values across live history: `pending` (includes runs whose final
  stage completed normally), `escalated`, `abandoned`.
- `intake_records` (SALSA-3-12) columns include `request_id`,
  `ticket_digest`, `requester_principal`, `risk_tier`, `target_refs`
  (JSONB carrying the declared ticket path), `disposition`,
  `admitted_at`. Runs admitted before SALSA-3-12 merged have **no**
  intake row.
- `approvals` (SALSA-2-05) rows carry `request_id`, `gate`, `state`
  (`reserved`/`consumed`/`revoked`), `granted_at`.

## 3. Required change

1. A read-only **runs read model** library (new workspace crate or a
   module in an existing read-side crate — plan decides) that derives,
   per distinct `request_id` in `evidence_records`: request ID,
   workflow type, declared ticket path (or `unknown` for
   pre-SALSA-3-12 runs), risk tier, a derived **status**, first and
   last activity timestamps, and total evidence-record count.
2. The derived status MUST partition every run into exactly one of the
   four operator queues named by `SCOPE.md §W3`: **in flight**,
   **awaiting ratification**, **escalated**, or **terminal** (with a
   terminal sub-status such as converged / abandoned / completed). The
   derivation rules MUST be documented in the crate and exercised by
   tests against representative envelope fixtures for each queue.
3. A `salsa runs` CLI verb that lists all runs (most recent activity
   first) with the columns from (1), supports `--queue
   <in-flight|awaiting-ratification|escalated|terminal>` filtering and
   `--json` output, and requires no prior knowledge of any request ID.
4. The read model and verb MUST be strictly read-only: no new tables,
   no migrations, no INSERT/UPDATE/DELETE statements anywhere in the
   new code (`SCOPE.md §W3`: "zero new write paths").
5. Derivation MUST NOT trust unvalidated envelope bytes blindly: a run
   whose latest envelope fails to parse is surfaced with status
   `unreadable` (grouped under escalated in queue filtering — an
   operator must look at it) rather than panicking or being silently
   dropped.

## 4. Acceptance criteria

1. [ ] `salsa runs` against the live factory database lists every
   distinct `request_id` present in `evidence_records`, with ticket
   path populated for every post-SALSA-3-12 admission and `unknown`
   for older runs (exit note shows the real output).
2. [ ] Every run maps to exactly one queue; `--queue` filters agree
   with the full listing (property exercised in tests across fixture
   envelopes for all four queues plus the unreadable case).
3. [ ] `--json` emits machine-readable output with the same fields,
   suitable for SALSA-3-19 (dashboard) and SALSA-3-20 (queue-depth
   alerting) to consume via the library seam — both consumers use the
   library, not the CLI text.
4. [ ] New code contains no write statements; tests run against a
   disposable scratch database per the normative harness in
   `crates/README.md` (never the `factory` database).
5. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`;
   ajv suite green from `contracts/tests`.
6. [ ] Exit note in `docs/reports/phase-3/` records the status
   derivation rules and the live `salsa runs` output.

## 5. Out of scope

- Any web/HTML surface (SALSA-3-19).
- Per-request timeline detail (SALSA-3-18).
- Spend roll-ups or any join against `model_gateway_attribution`
  (SALSA-3-18/3-19).
- Alerting (SALSA-3-20).
- New tables, migrations, write paths, or schema changes of any kind.
- Backfilling intake rows for pre-SALSA-3-12 runs.

## 6. Permitted new dependencies

None. The workspace already provides sqlx, serde, serde_json, tokio,
and clap; table rendering uses plain formatting.

## 7. Amendment

(amended 2026-11-30, architect ruling on discovery escalations E1–E3,
`docs/reports/phase-3/SALSA-3-17-discovery.md` §11)

- **E1 (ticket path not persisted).** The Verified-facts bullet
  claiming `target_refs` carries the declared ticket path is **refuted
  by source** (`crates/intake/src/lib.rs:362-378` — pins only) and is
  withdrawn. Ruling: the ticket-path column reads
  `intake_records.declared_ticket_path` where present — the column
  SALSA-3-21 adds — and renders `unknown` otherwise. AC1 is reworded
  accordingly below. SALSA-3-17 does **not** depend on SALSA-3-21; the
  column simply lights up once 3-21's backfill-free migration lands.
- **E2 (no queue for ratified-not-yet-dispatched).** Ruling: a latest
  record of `accepted` that is a grant maps to **in flight** with
  sub-status `ratified`; an `accepted` disposition resolution maps to
  **in flight** with sub-status `resolution-accepted`. Rationale: in
  both states the factory or operator owes a next action — surfacing
  them as in flight prevents silent stalls, which is the point of the
  index.
- **E3 (mid-planning runs invisible).** Ruling: scope is widened — the
  index MUST also list admitted runs that have an `intake_records` row
  but zero `evidence_records` rows (the source-backed detection signal
  from discovery §11-E3), as **in flight** with sub-status `planning`.
- **AC1 is restated as:** `salsa runs` against the live factory
  database lists every distinct `request_id` present in
  `evidence_records` **or** `intake_records`, with ticket path from
  `declared_ticket_path` where present and `unknown` otherwise (exit
  note shows the real output).
