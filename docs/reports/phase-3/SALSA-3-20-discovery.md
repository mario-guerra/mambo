# SALSA-3-20 discovery: minimal alerting — source-verified specification

Sub-ticket SALSA-3-20-01 (discovery-only gate for SALSA-3-20, "Minimal
alerting: verify-chain, queue depth, daily spend"). **Target ref:**
`feeb373` (branch `build/salsa-3-20`); every `file:line` citation below is
verified at this ref. This report is the single permitted artifact of this
sub-ticket; no production code, manifest, compose, configuration, or
remediation-plan change is made here. Implementation is SALSA-3-20-02 and
is gated on explicit operator/architect approval of §12 below.

Verdict up front: **no blocking escalation**. All three read seams exist
as importable library APIs, every table the alerter must read already
grants `SELECT` to an existing credential, connection-level write
prohibition is achievable without DDL, and the implementation needs no
dependency outside the locked workspace graph. One judgment call (the
read-only credential mechanism, §7) is explicitly surfaced for approval.

---

## 1. Binding inputs audited at the target ref

- Parent ticket: `docs/tickets/phase-3/SALSA-3-20-minimal-alerting.md` —
  three checks (§2.1), one channel abstraction with local JSONL default +
  optional generic webhook (§2.2), dedup/reminder/recovery (§2.3),
  compose service with runtime-before-store boot and offline boot test
  (§2.4), read-only toward every factory store except its own alerts file
  — "no tables, no migrations, no database writes" (§2.5), rows 2.12/3.5
  flipped in the same commit (§2.6). Permitted new dependencies: **none**
  — "Workspace-existing crates only: tokio … and `reqwest 0.12`" (§5).
- Rules of engagement: `docs/tickets/phase-3/README.md:11-47` (one
  commit, no trailers, DoD = fmt/clippy/test from `crates/` + ajv suite
  from `contracts/tests`, remediation-row flip in the same commit is the
  one permitted edit outside `docs/reports/phase-3/`).
- `.lockedfiles` (14 globs): `contracts/schemas/*`, `contracts/tests/*`,
  `docs/policies/*`, `docs/architecture/adr/*`,
  `docs/architecture/reference-architecture.md`, `docs/critiques/*`,
  `docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
  `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
  `.gitignore`, `AGENTS.md`. **`infra/compose/*` is not locked**;
  `crates/**`, `docs/audit/*`, and `docs/reports/phase-3/**` are not
  locked. Verified by reading the file in full.
- Remediation rows, exact current text
  (`docs/audit/remediation-plan-2026-11-29.md`):
  - Row 2.12 (line 60): `| 2.12 | No alerting | Minimal alerting absorbed
    into W3: scheduled verify-chain + queue depth + daily spend, one
    notification channel | W3 | OPEN | Scheduled job config; a fired test
    alert |`
  - Row 3.5 (line 69): `| 3.5 | No same-day spend alerts | Folded into W3
    alerting (see 2.12) | W3 | OPEN | Daily-spend alert fires in test |`
  - Status vocabulary and the `REMEDIATED (pending re-audit)` flip format:
    lines 7–9; evidence-column style precedent: rows 1.5 (line 41) and
    1.6 (line 42).
- Workspace: `crates/Cargo.toml:1-19` — 16 members (runs landed since
  SALSA-3-17), resolver `"3"`, workspace lints `unsafe_code = "forbid"`
  (`crates/Cargo.toml:27-28`).
- Frozen runs contract: `docs/reports/phase-3/SALSA-3-17-discovery.md`
  and `docs/reports/phase-3/SALSA-3-17-implementation-delta.md`
  (freeze sections §5 "Frozen query shapes", §7 "Frozen public API",
  §8 "Frozen JSON byte contract").
- Test conventions: `crates/README.md:115-152` — the normative
  disposable-database harness (`SALSA_TEST_{ADMIN,MIGRATE,WRITER}_DATABASE_URL`,
  never a database named `factory`, zero-residue assertion), reference
  implementations `crates/model-gateway/tests/ledger_postgres.rs` and
  `crates/gh/tests/credential_store.rs`.

## 2. Seam 1 — evidence-chain verification

**Where the logic lives.** The verification engine is the `evidence`
library crate, not the CLI. `salsa verify-chain` is a thin renderer:
`crates/salsa-cli/src/main.rs:350` dispatches
`Command::VerifyChain { json }` to `verify_chain_command`
(`main.rs:787-831`), which resolves `FACTORY_WRITER_DATABASE_URL`
(`DATABASE_URL_ENV`, `main.rs:62`, via `database_url()`, `main.rs:438-439`)
and calls `verify_chain_database_url` imported from `evidence`
(`main.rs:43`). `crates/consistency` is a different concern
(span/attribution/binding consistency reports,
`crates/consistency/src/lib.rs:16-56`) and is **not** the chain seam.

**Exact signatures and types** (`crates/evidence/src/lib.rs`):

- `pub async fn verify_chain(pool: &PgPool) -> Result<ChainVerification, EvidenceError>`
  (`lib.rs:459`). Runs entirely inside one transaction explicitly set to
  `REPEATABLE READ READ ONLY` (`lib.rs:461-463`) — the database itself
  rejects any write on this path. It walks `evidence_records` in `seq`
  order recomputing hashes, then checks the `chain_head` cursor
  (`lib.rs:509-521`).
- `pub fn verify_chain_database_url(database_url: &str) -> Result<ChainVerification, EvidenceError>`
  (`lib.rs:531-535`) — the synchronous CLI wrapper. It builds its **own**
  current-thread Tokio runtime and `block_on`s (`with_database_url`,
  `lib.rs:567-583`). **The alerter must not call this wrapper**: invoking
  it from inside the alerter's runtime would panic ("Cannot start a
  runtime from within a runtime"). The async `verify_chain(pool)` is the
  correct seam.
- Verdict types: `ChainVerification::{Clean { records_checked, chain_head }, Broken(ChainBreak)}`
  (`lib.rs:35-40`); `ChainHead { last_seq: i64, last_hash: String }`
  (`lib.rs:28-31`); `ChainBreak { seq: i64, reason: ChainBreakReason }`
  (`lib.rs:45-48`); `ChainBreakReason::{SequenceGap, PreviousHashMismatch,
  RecordHashMismatch, ChainHeadMismatch}` with stable wire strings via
  `as_str()` (`lib.rs:52-69`).
- Error taxonomy: `EvidenceError::{InvalidEnvelope, Runtime, Database(sqlx::Error),
  StaleResolution, ConflictingConsumption}` (`lib.rs:73-87`); implements
  `Display`/`Error`/`From<sqlx::Error>` (`lib.rs:89-123`). On the
  verification path only `InvalidEnvelope`, `Runtime`, and `Database` can
  occur.

**Importability.** `evidence` is a plain library crate
(`crates/evidence/Cargo.toml`) already depended on by `runs`
(`crates/runs/Cargo.toml:14`) and `salsa-cli`; it carries no CLI coupling.
A new crate adds `evidence = { path = "../evidence" }` and calls
`evidence::verify_chain(&pool).await`. Read/write behavior: read-only by
construction (the `READ ONLY` transaction, `lib.rs:461`).

**Existing scheduled verification (context, unchanged by this ticket):**
the `verify-chain` compose service (`infra/compose/docker-compose.yml:143-167`)
shells `salsa verify-chain --json` in a daily `while` loop and **exits on
failure** — it is a log, not an alert. The alerter complements it;
removing or altering that service is out of scope.

## 3. Seam 2 — daily-spend ledger (SALSA-3-04)

**Schema** (`crates/model-gateway/migrations/0002_daily_spend_ledger.sql:7-12`):

```sql
CREATE TABLE model_gateway_daily_spend (
    day DATE PRIMARY KEY,
    reserved_usd DOUBLE PRECISION NOT NULL CHECK (reserved_usd >= 0),
    attributed_usd DOUBLE PRECISION NOT NULL CHECK (attributed_usd >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
```

Grants: `GRANT SELECT, INSERT, UPDATE … TO factory_writer`
(`0002_daily_spend_ledger.sql:17`) — `SELECT` is available to the existing
runtime credential. Numeric representation is `DOUBLE PRECISION` (`f64`
end-to-end: `DailySpendLedger::reserve(&self, charge_usd: f64, ceiling_usd: f64)`,
`crates/model-gateway/src/ledger.rs:44`).

**UTC-day computation.** The day is computed **server-side** —
`(now() AT TIME ZONE 'utc')::date` in both `RESERVE_SQL`
(`ledger.rs:70-88`) and `RECONCILE_SQL` (`ledger.rs:90-96`) — "so every
gateway process shares one clock authority" (`ledger.rs:49-50`). The
alerter must use the same server-side expression, never a client clock.

**Ceiling configuration.** The ceiling is **not an env var**. It lives in
the versioned routing policy `config/routing.v2.toml:20-21`
(`[daily_ceiling]` / `usd = 50.0`) and is parsed by
`model_gateway::RoutingTable` — re-exported at
`crates/model-gateway/src/lib.rs:40`
(`pub use routing::{PriceCard, Route, RoutingError, RoutingTable}`), with
`RoutingTable::load(path)` (`crates/model-gateway/src/routing.rs:73-76`),
accessor `daily_ceiling_usd()` (`routing.rs:92-97`), and fail-closed
parsing `parse_daily_ceiling` ("required, finite, positive",
`routing.rs:182-194`). Production path resolution precedent: the file is
read from the repository root —
`repo_root.join("config/routing.v2.toml")`
(`crates/salsa-cli/src/plan.rs:172`,
`crates/orchestration/src/lib.rs:287`,
`crates/orchestration/src/execution/wiring.rs:77`) — and containers see
the repo as a read-only mount at `/srv/repo`
(`docker-compose.yml:67-68, 104-105`; `SALSA_CONFIG_ROOT: /srv/repo`,
`docker-compose.yml:61`). The warning **fraction** does not exist today
anywhere; it is a new alerter-owned env knob (§12.5).

**Correct read-only "spend so far today" query** (new, SELECT-only,
mirrors the ledger's own day expression):

```sql
SELECT COALESCE(
         (SELECT reserved_usd + attributed_usd
            FROM model_gateway_daily_spend
           WHERE day = (now() AT TIME ZONE 'utc')::date),
         0.0)::double precision AS spent_usd,
       (now() AT TIME ZONE 'utc')::date::text AS utc_day
```

`COALESCE` covers the no-row-yet day (first admission of a day creates
the row, `RESERVE_SQL` INSERT arm, `ledger.rs:71-73`). "Spend so far
today" deliberately includes standing reservations — that is exactly the
quantity the ceiling check refuses against
(`ledger.rs:77-79: reserved_usd + attributed_usd + EXCLUDED.reserved_usd <= $2`),
so the warning fires on the same scale as the hard stop. The configured
ceiling comes from `RoutingTable::daily_ceiling_usd()` as above. No
existing read seam exports this query; the gateway only reserves and
reconciles (`ledger.rs:44-45`), so the alerter owns this one read.

## 4. Seam 3 — queue depth via the frozen runs crate

**Public API at the target ref** (`crates/runs/src/lib.rs`), compared
item-by-item against the SALSA-3-17 freeze
(`SALSA-3-17-implementation-delta.md` §7 "Frozen public API", §8 "Frozen
JSON byte contract"):

| Item | Target ref | Frozen contract | Match |
|---|---|---|---|
| `Queue` enum: `InFlight, AwaitingRatification, Escalated, Terminal` | `lib.rs:44-54` | §7 | ✅ |
| `Queue::as_str()` wire spellings `in-flight`, `awaiting-ratification`, `escalated`, `terminal` | `lib.rs:56-67` | §7/§8 | ✅ |
| `Queue: Serialize` via `serialize_str(as_str())` | `lib.rs:75-80` | §8 | ✅ |
| `SubStatus` variants: `Planning, Converged, Ratified, ExecutionDispatched, ResolutionAccepted, EscalationGate(String), Unreadable, Unknown, Abandoned, Rejected, Completed` | `lib.rs:83-110` | §7 | ✅ |
| `SubStatus::label()` wire spellings (incl. verbatim gate, `unreadable`, `unknown` via `UNKNOWN` const `lib.rs:39`) | `lib.rs:111-129` | §7/§8 | ✅ |
| `RunSummary` — serde field declaration order is the frozen JSON key order: `request_id, workflow_type, ticket_path, risk_tier, queue, sub_status, first_activity_at, last_activity_at, evidence_record_count` | `lib.rs:142-156` | §7/§8 | ✅ |
| `RunsFilter { queue: Option<Queue> }`, `Default` | `lib.rs:159-162` | §7 | ✅ |
| `RunsError::{Database(sqlx::Error), Corrupt(String)}`; malformed envelopes are **never** errors — they classify `escalated/unreadable` | `lib.rs:164-189` | §7 | ✅ |
| `RunsStore::new(pool: PgPool)`, `pub async fn list(&self, filter: &RunsFilter) -> Result<Vec<RunSummary>, RunsError>` | `lib.rs:532-551` | §7 | ✅ |
| Frozen query shapes: capability probe + single-array approvals batch, both `SELECT`-only | `CAPABILITY_SQL` `lib.rs:195`, `APPROVALS_SQL` `lib.rs:199` (guard test `lib.rs:1075-1076`) | §5 | ✅ |
| Queue decision table incl. unreadable ⇒ `Escalated`/`Unreadable` | `lib.rs:356-357, 378-405, 466-516` | §6 | ✅ |

Semantic comparison verdict: **the target-ref `runs` crate matches the
frozen SALSA-3-17 contract in names, signatures, serialization, and
classification behavior.** No drift found.

**Consumers at this ref:** exactly one — `salsa runs`
(`crates/salsa-cli/src/runs.rs:18` imports
`::runs::{Queue, RunSummary, RunsFilter, RunsStore}`; `runs.rs:89` calls
`RunsStore::new(pool.clone()).list(&filter)`). SALSA-3-18/3-19 are the
named future consumers (delta §5). The alerter is a new read-only
consumer; it changes nothing in the crate, so all consumers remain
protected.

**Queue-depth and unreadable derivation for alerting:** one
`list(&RunsFilter::default())` per cycle (the full universe — a filtered
call per queue would be four queries for no benefit), then in-memory
counts: `escalated` = summaries with `queue == Queue::Escalated`;
`awaiting-ratification` and `in-flight` counts likewise; unreadable = any
summary with `sub_status == SubStatus::Unreadable` (a subset of
`Escalated` by the decision table, `lib.rs:356-357` — it is nevertheless
a distinct alert condition per the parent ticket §2.1). Read/write
behavior: `SELECT`-only by construction (frozen §5 shapes; the crate's
own test asserts both constants start with `SELECT `, `lib.rs:1075-1076`).

## 5. Service and boot patterns (compose, Dockerfile, SALSA-3-16 lesson)

**Compose conventions** (`infra/compose/docker-compose.yml` — not a
locked path, §1):

- Build: `build: { context: ../.., dockerfile: infra/compose/Dockerfile.<name> }`
  (intake, `:53-57`; planning-endpoint, `:89-93`; verify-chain, `:143-146`).
- Env injection from `.env` with fail-closed `:?` interpolation for
  secrets (`:9-11, 58-66, 95-103`); database URLs are composed inline:
  `postgresql://factory_writer:${FACTORY_WRITER_PASSWORD}@postgres:5432/factory`
  (`:66, 97, 148`).
- Repo mounted read-only where config is read at runtime:
  `../..:/srv/repo:ro` (`:67-68, 104-105`).
- Healthchecks: HTTP-status probe (intake, `:71-78`) or **marker-file
  probe** (`planning-endpoint`, `:107-109`:
  `test: ["CMD", "test", "-f", "/tmp/deployment-registered"]`).
- `depends_on: postgres: condition: service_healthy` (`:79-84`), network
  `control-plane` (`:84-85`), named volumes under `volumes:` (`:174-181`).
- Loopback-only port exposure where a port exists at all (`:69-70,
  28-29`); the alerter needs **no** published port.
- `Dockerfile.intake` (template): `rust:1.85-alpine` builder + `apk add
  build-base`, `COPY crates` + contracts dirs, `cargo build --release
  --package <p> --bin <b>`, `alpine:3.20` runtime stage, `ENTRYPOINT`
  (`infra/compose/Dockerfile.intake:1-19`). `Dockerfile.verify-chain`
  shows the salsa-cli variant.
- Smoke conventions: `infra/compose/smoke.sh` retries `docker compose
  exec` probes (`smoke.sh:6-18`).

**SALSA-3-16 lesson (E3-08), binding boot order:** the runtime must exist
before the store. `crates/intake/src/bin/intake-server.rs:25-35` is the
canonical shape: parse env → `tokio::runtime::Builder::new_multi_thread().enable_all().build()`
→ scoped `runtime.enter()` guard → construct state (SQLx `connect_lazy`
spawns a pool-maintenance task and panics without a reactor) →
`runtime.block_on(serve(...))`. Exit note:
`docs/reports/phase-3/SALSA-3-16-exit-note.md:18-27`.

**Offline boot regression pattern:** `crates/intake/tests/boot.rs` —
unconditional, fully offline: spawns the real compiled binary via
`env!("CARGO_BIN_EXE_intake-server")` (`boot.rs:82`) with `env_clear()`
and a syntactically valid but unreachable database URL
(`postgres://factory_boot_probe@127.0.0.1:1/void`, `boot.rs:22`;
`connect_lazy` never dials at construction, `boot.rs:6-9`), polls a
readiness probe under a 30 s deadline (`boot.rs:24-25, 100-120`), kills
and reaps the child on every exit path via a `ChildGuard` drop guard
(`boot.rs:29-36`), and redacts the URL from captured stderr
(`boot.rs:50-57`).

## 6. Channel, state, and configuration facts

- **HTTP posting precedent:** `reqwest = { version = "0.12",
  default-features = false, features = ["json", "rustls-tls"] }` in
  `crates/intake/Cargo.toml:17`, `crates/gh/Cargo.toml:22`,
  `crates/salsa-cli/Cargo.toml:26` (and `rustls-tls`-only in
  `crates/model-gateway/Cargo.toml:14`). Locked at `reqwest 0.12.28`
  (`crates/Cargo.lock:2689-2690`). The parent ticket names exactly this
  (§5).
- **tokio:** locked at `1.54.1` (`crates/Cargo.lock:3621-3622`); the
  `time` feature is already compiled into the graph
  (`crates/gh/Cargo.toml:29`, `crates/model-gateway/Cargo.toml:17`,
  `crates/stage-runner/Cargo.toml:20`); `rt-multi-thread`/`macros`
  everywhere. Enabling additive features on an already-locked crate
  version is not a new dependency.
- **File-append precedent:** `fs::OpenOptions::new().create(true).append(true)`
  + `writeln!` per line (`crates/orchestration/src/lib.rs:260-268`, the
  `SALSA_PLANNING_EFFECT_LOG` audit log) — line-delimited append-only is
  an established convention.
- **Env config conventions:** `SALSA_*`-prefixed, parsed in `main` with
  usable defaults for non-secrets (`intake-server.rs:3-7, 17-24`);
  secrets only ever arrive via env and are redacted from diagnostics
  (`boot.rs:50-57`); no secret or model-name literals in tracked files
  (parent ticket §2.2; the alerter needs no model names at all —
  `RoutingTable::daily_ceiling_usd()` reads only the ceiling).
- **Alert-state without a database write path:** the parent ticket
  permits exactly one writable surface — "its own alerts file" (§2.5).
  Dedup/reminder/recovery state therefore lives **in process**, made
  durable by replaying the alerter's own append-only JSONL event journal
  on startup (§12.4). No table, no migration, no factory-store write.
  Precedents: append-only JSONL file above; `chain_head`-style replay is
  unnecessary because the journal is small and single-writer.
- **Structured logging:** `tracing 0.1.44` is in the graph
  (`crates/evidence/Cargo.toml:21`); plain `eprintln!`/`println!`
  structured lines are the binary-level precedent
  (`intake-server.rs`, `salsa-cli`). The alerter will emit one structured
  log line per cycle (§12.8) with `println!`-style JSON — no new logging
  dependency.

## 7. Database-role / credential plan (read-only proof)

**Roles that exist:** only `factory_migrate` and `factory_writer`
(`infra/compose/postgres-init/01-roles.sh:9-13`); no read-only role
exists, and `postgres-init` scripts run only on first initdb of an empty
volume — adding one there would not apply to the live stack, and creating
one via migration is DDL the parent ticket forbids ("no tables, no
migrations, no database writes", §2.5).

**Grant audit — every table the alerter reads already grants `SELECT` to
`factory_writer`:**

| Read | Table(s) | Grant |
|---|---|---|
| chain verification | `evidence_records`, `chain_head` | `crates/evidence/migrations/0001_evidence_store.sql:36-37` |
| runs universe | `intake_records` | `crates/intake/migrations/0001_intake_records.sql:54` |
| runs corroboration | `approvals` | `crates/approvals/migrations/0001_approvals.sql:20` |
| daily spend | `model_gateway_daily_spend` | `crates/model-gateway/migrations/0002_daily_spend_ledger.sql:17` |

**Precedent:** the existing read-only `verify-chain` compose service
already runs on `FACTORY_WRITER_DATABASE_URL`
(`docker-compose.yml:147-148`).

**Write prohibition without DDL (the judgment call):** the alerter
connects with the `factory_writer` credential but builds its pool with
the session characteristic `default_transaction_read_only = on` (sqlx
`PgConnectOptions::options([("default_transaction_read_only", "on")])`),
so PostgreSQL itself rejects any write on every connection of the
alerter's pool — credential-plus-connection-level prohibition, no new
role, no DDL. `evidence::verify_chain` additionally sets its transaction
`READ ONLY` explicitly (`lib.rs:461`), and both runs queries and the
spend query are `SELECT`-only. The implementation test matrix (§12.10)
includes an integration proof that an `INSERT` through the alerter's pool
fails. A dedicated `factory_reader` role would be strictly stronger but
requires operator-executed DDL on the live database — out of this
ticket's authority; if the architect prefers it, that is an approval-time
disposition on this report, not a code change the builder may invent.

## 8. Producer-to-consumer flows

```text
chain integrity:
  writers (EvidenceStore::append*, factory_writer)
    -> evidence_records + chain_head                     [factory DB]
    -> evidence::verify_chain(&pool)  (READ ONLY txn)    [lib.rs:459]
    -> ChainVerification::{Clean|Broken(ChainBreak)}
    -> alerter condition `chain_broken` -> channel

queue depth / unreadable:
  intake (intake_records) + evidence writers + approvals writers
    -> RunsStore::list(&RunsFilter::default())           [runs lib.rs:551]
    -> Vec<RunSummary> {queue, sub_status}
    -> in-memory counts: escalated / awaiting-ratification / in-flight
       + any SubStatus::Unreadable
    -> alerter conditions -> channel

daily spend:
  model-gateway admission (RESERVE_SQL) + reconciliation (RECONCILE_SQL)
    -> model_gateway_daily_spend (one row per UTC day)   [migration 0002]
    -> alerter SELECT (server-side UTC day, §3)
    + RoutingTable::load(<repo>/config/routing.v2.toml).daily_ceiling_usd()
    -> spent >= warn_fraction * ceiling -> condition -> channel
```

## 9. Dependency diff (no-new-dependency proof)

Prospective `crates/alerter/Cargo.toml` dependencies, each already in the
locked graph at the exact resolved version:

| Dependency | Spec | Already locked via |
|---|---|---|
| `evidence` | path | workspace member |
| `runs` | path | workspace member |
| `model-gateway` | path (RoutingTable only) | workspace member |
| `tokio` | `1`, features `rt-multi-thread, macros, time, signal` | `1.54.1` (`Cargo.lock:3621`); `time` already enabled by gh/model-gateway/stage-runner |
| `sqlx` | `0.8.6`, `postgres, runtime-tokio` | every DB crate (e.g. `runs/Cargo.toml:17`) |
| `reqwest` | `0.12`, `json, rustls-tls` | `0.12.28` (`Cargo.lock:2689`); intake/gh/salsa-cli |
| `serde` / `serde_json` | `1` / `1.0` | workspace-wide |
| `chrono` | `0.4.45`, `serde` | `runs/Cargo.toml:13`, intake |

`Cargo.lock` changes only mechanically (one new `[[package]] alerter`
entry with path deps); **no new external package, no version bump**. This
satisfies the parent ticket §5 ("Permitted new dependencies: None").

## 10. Prospective modified-file inventory and locked-path audit

For the implementation sub-ticket SALSA-3-20-02 (this discovery commit
touches only the first row's sibling — the report itself):

| Path | Change | `.lockedfiles` match? |
|---|---|---|
| `docs/reports/phase-3/SALSA-3-20-discovery.md` | **this report (only file of 3-20-01)** | No (reports dir unlocked) |
| `crates/alerter/` (new: `Cargo.toml`, `src/main.rs`, `src/lib.rs` + modules, `tests/`) | new crate | No (`crates/**` unlocked) |
| `crates/Cargo.toml` | add `"alerter"` member | No |
| `crates/Cargo.lock` | mechanical member addition | No |
| `infra/compose/Dockerfile.alerter` | new, from `Dockerfile.intake` template | No (`infra/plane-b/*` is the only locked infra glob) |
| `infra/compose/docker-compose.yml` | add `alerter` service + `alerter-alerts` volume | No |
| `infra/compose/README.md` | document the alerter service/volume | No |
| `docs/audit/remediation-plan-2026-11-29.md` | rows 2.12 (line 60) and 3.5 (line 69) **only** → `REMEDIATED (pending re-audit)` + evidence | No (ratified same-commit exception, phase-3 README:38-46) |
| `docs/reports/phase-3/SALSA-3-20-exit-note.md` | new exit note | No |

**Not touched:** `contracts/schemas/*` (locked — the alert event schema
is code-owned and documented, never a new schema file), `contracts/tests/*`
(locked), `config/*` (no new tracked config; thresholds are env),
`infra/compose/postgres-init/*` (no role change, §7), any migration
directory (no DDL), `crates/runs`/`crates/evidence`/`crates/model-gateway`
sources (frozen producer contracts). **Conclusion: no `.lockedfiles`
impact; no escalation required.**

## 11. Scratch-database and test strategy facts

Per the normative convention (`crates/README.md:115-152`): DB-backed
suites provision a uniquely named scratch database from
`SALSA_TEST_ADMIN_DATABASE_URL`, apply migration SQL via
`SALSA_TEST_MIGRATE_DATABASE_URL`, exercise via
`SALSA_TEST_WRITER_DATABASE_URL`, drop + assert zero residue, never touch
a database named `factory`, stay `#[ignore]`d with the marker string.
Reference harnesses exist and are directly reusable as templates:
`crates/model-gateway/tests/ledger_postgres.rs` (factory guard,
panic-safe cleanup, residue assertion) and `crates/runs/tests/runs_postgres.rs`
(same harness, already applies the evidence/intake/approvals migrations —
exactly the tables the queue check needs; `runs_postgres.rs:1-30`).

- **Broken-chain fixture:** scratch DB + evidence migration; append valid
  records through `EvidenceStore` (writer URL), then corrupt one
  `record_hash` (or `chain_head`) via the migrate/admin connection —
  `factory_writer` deliberately cannot `UPDATE evidence_records`
  (`0001_evidence_store.sql:36`), which is itself evidence the corruption
  path needs the harness role; assert `ChainVerification::Broken` and a
  fired `chain_broken` alert event.
- **Threshold manipulation via env:** queue check — seed one in-flight
  run (runs_postgres.rs fixtures) and set the in-flight max to 0;
  spend check — insert a ledger row via writer URL and set the warning
  fraction below `spent/ceiling`. Both are pure env knobs (§12.5); the
  live stack is never touched (parent AC2's live demonstration lowers the
  same env values on the compose service, transiently, operator-driven).
- **Webhook test against a local listener:** bind
  `std::net::TcpListener` on `127.0.0.1:0` (precedent: `boot.rs:39-46`,
  and gh's fake endpoints in `crates/gh/tests`), point
  `SALSA_ALERTER_WEBHOOK_URL` at it, assert the POSTed JSON body equals
  the event contract and that **no** local sink file is written
  (one-channel exclusivity).
- **Offline boot:** `CARGO_BIN_EXE_alerter` clone of `boot.rs` (§5).

## 12. Implementation Specification (binding for SALSA-3-20-02)

### 12.1 Crate and module layout

New workspace member `crates/alerter` (package `alerter`, binary
`alerter`), added to `crates/Cargo.toml` members. Modules:
`config.rs` (env parsing/validation), `event.rs` (alert event types +
serde), `state.rs` (condition state machine + journal replay),
`checks/{chain.rs,queue.rs,spend.rs}` (adapters), `channel.rs`
(trait + `LocalJsonlSink` + `WebhookSink`), `main.rs` (boot + loop).
Dependencies exactly as §9. Workspace lints apply (`unsafe_code = forbid`).

### 12.2 Adapter calls and condition keys

One check cycle evaluates, in order, producing `ConditionState` for each
stable **condition key**:

| Condition key | Adapter call | Active when |
|---|---|---|
| `chain_broken` | `evidence::verify_chain(&pool).await` (§2) | `ChainVerification::Broken(_)`; payload carries `seq` + `reason.as_str()` |
| `queue_escalated` | `RunsStore::list(&RunsFilter::default())` (§4) | count(`Queue::Escalated`) > 0; payload carries count + up to 10 request ids |
| `queue_unreadable` | same listing | any `SubStatus::Unreadable`; payload carries offending request ids |
| `queue_awaiting_ratification_depth` | same listing | count(`AwaitingRatification`) > `SALSA_ALERTER_AWAITING_RATIFICATION_MAX` |
| `queue_in_flight_depth` | same listing | count(`InFlight`) > `SALSA_ALERTER_IN_FLIGHT_MAX` |
| `daily_spend_warning` | spend query + `RoutingTable::daily_ceiling_usd()` (§3) | `spent_usd >= warn_fraction * ceiling_usd`; payload carries `utc_day`, `spent_usd`, `ceiling_usd`, `warn_fraction` |
| `check_failed:chain` / `check_failed:queue` / `check_failed:spend` | any adapter `Err(_)` (incl. unreachable DB, unreadable routing TOML) | the error, with the database URL and any secret redacted |

Healthy semantics: a condition absent this cycle and inactive previously
emits nothing. A run listing is performed once per cycle and shared by
the four queue conditions. `RunsError::Corrupt` and `RunsError::Database`
both surface as `check_failed:queue` (the crate guarantees malformed
envelopes classify as unreadable rather than erroring, `lib.rs:167-171`).

### 12.3 Alert event schema (versioned, code-owned)

One JSON object per line, identical bytes for local sink and webhook body
(`Content-Type: application/json`, one event per POST):

```json
{"schema":"salsa-alert.v1","kind":"fired|reminder|recovered",
 "condition":"<condition key>","check":"chain|queue|spend",
 "at":"<RFC3339 UTC>","detail":{...condition-specific payload...}}
```

Field order is the serde declaration order above and is stable. `detail`
is condition-specific (§12.2). No file is added to `contracts/schemas/`
(locked); the schema is defined by the `event.rs` serde types, documented
in the exit note, and guarded by a unit test asserting the serialized key
order and a golden line.

### 12.4 Durable dedup state machine and JSONL lifecycle

Per condition key: `Healthy` → (active observation) → emit `fired`,
record `fired_at` → while active, emit `reminder` only when
`now - last_emitted_at >= reminder_interval` → (inactive observation)
→ emit exactly one `recovered` → `Healthy`. A `check_failed:*` condition
participates identically. State is in-process, reconstructed at startup
by replaying the alerter's own append-only **journal**:

- `SALSA_ALERTER_STATE_PATH` (default `/var/lib/salsa/alerts/state.jsonl`)
  — every emitted event is appended here (`OpenOptions::append`,
  `writeln!`, flushed per line via the write syscall; §6 precedent)
  **regardless of channel**. This file is internal state, not a
  notification route — it is the only way to satisfy restart-safe dedup
  under the no-database-write rule (§6) and does not constitute fan-out.
- Replay: read line-by-line; each well-formed event updates the
  condition's last kind/timestamp. A malformed or truncated final line is
  skipped with a warning (fail toward re-firing one duplicate alert, never
  toward silence). A malformed interior line is skipped identically.
  Missing file = clean slate. Directory is created at boot
  (`create_dir_all`); default permissions; the compose volume supplies
  the path.
- Shutdown: SIGTERM/SIGINT (tokio `signal`) stops the loop after the
  current cycle; appends are per-line flushed so no buffered loss exists.

### 12.5 Environment configuration matrix

| Variable | Type | Default | Validation | Secret | Component |
|---|---|---|---|---|---|
| `FACTORY_WRITER_DATABASE_URL` | URL | **required** | non-empty | yes (redacted) | all three checks |
| `SALSA_ALERTER_CHANNEL` | `local` \| `webhook` | `local` | enum | no | channel selection |
| `SALSA_ALERTER_ALERTS_PATH` | path | `/var/lib/salsa/alerts/alerts.jsonl` | parent creatable | no | local sink |
| `SALSA_ALERTER_STATE_PATH` | path | `/var/lib/salsa/alerts/state.jsonl` | parent creatable | no | dedup journal |
| `SALSA_ALERTER_WEBHOOK_URL` | URL | — (required iff channel=webhook) | http(s) | **yes** (never logged) | webhook sink |
| `SALSA_ALERTER_WEBHOOK_TIMEOUT_SECS` | u64 | `10` | ≥1 | no | webhook sink |
| `SALSA_ALERTER_INTERVAL_SECS` | u64 | `300` | ≥1 | no | scheduler |
| `SALSA_ALERTER_REMINDER_SECS` | u64 | `21600` | ≥ interval | no | dedup |
| `SALSA_ALERTER_IN_FLIGHT_MAX` | u64 | `10` | — | no | queue check |
| `SALSA_ALERTER_AWAITING_RATIFICATION_MAX` | u64 | `5` | — | no | queue check |
| `SALSA_ALERTER_SPEND_WARN_FRACTION` | f64 | `0.8` | finite, 0 < f ≤ 1 | no | spend check |
| `SALSA_ALERTER_CONFIG_ROOT` | path | `.` (compose sets `/srv/repo`) | — | no | ceiling lookup (`<root>/config/routing.v2.toml`) |

**Proof of the zero-config default:** with only
`FACTORY_WRITER_DATABASE_URL` set, channel = local JSONL, paths/interval/
thresholds/reminder all take the usable defaults above — satisfying
parent AC4 and the member requirement. Invalid values fail startup with a
message that never echoes a secret. Thresholds, channel, and reminder all
come from env — no model-name or secret literal enters any tracked file.

### 12.6 Selected-channel contract

`trait AlertChannel { async fn deliver(&self, event: &AlertEvent) -> Result<(), ChannelError>; }`
with two implementations, **both always compiled and tested**:
`LocalJsonlSink` (appends the event line to `SALSA_ALERTER_ALERTS_PATH`)
and `WebhookSink` (reqwest POST, per-request timeout, success = 2xx).
At startup exactly **one** is instantiated from `SALSA_ALERTER_CHANNEL`
and held as `Box<dyn AlertChannel>`; there is no fan-out path — when
`webhook` is selected the local *sink* file is never written (the state
*journal* of §12.4 is written in both modes and is not a channel).
Webhook delivery failure/timeout: log a redacted error, leave the event
marked undelivered in memory, re-attempt (at-least-once) on the next
cycle; delivery failures never block state transitions or other
conditions. Local-sink append failure is fatal-logged and retried next
cycle identically.

### 12.7 Startup, scheduling, health, failure policy

Boot order (SALSA-3-16, §5): parse/validate env → build multi-thread
runtime → `runtime.enter()` → construct `PgPool` via
`PgPoolOptions::connect_lazy_with` using `PgConnectOptions` from the URL
**plus `options([("default_transaction_read_only","on")])`** (§7) and the
reqwest client (if webhook) → create alerts/state dirs, replay journal →
write the readiness marker file `<alerts dir>/alerter-ready` → `block_on`
the loop. The marker means "booted and scheduling"; it is written before
the first database contact so offline boot is provable. Scheduling:
`tokio::time::interval` with `MissedTickBehavior::Delay`; cycles never
overlap (single task; a slow cycle delays the next tick). Partial-check
failure: each check is independent; one failing check raises its
`check_failed:*` condition while the others still run. Database-down:
all three raise `check_failed:*` (deduplicated like any condition);
process stays up and recovers automatically. Health: compose healthcheck
`test -f /var/lib/salsa/alerts/alerter-ready` (planning-endpoint marker
precedent, §5).

### 12.8 Logging

One structured line per cycle to stdout:
`{"cycle":N,"at":...,"checks":{"chain":"ok|active|error","queue":...,"spend":...},"transitions":[...],"channel":"local|webhook","delivered":bool}` —
no URL, credential, or webhook address ever appears; errors embed
pre-redacted strings only.

### 12.9 Compose and Dockerfile design

- `infra/compose/Dockerfile.alerter`: exact `Dockerfile.intake` shape
  (§5) — `rust:1.85-alpine` builder, `COPY crates` +
  `contracts/schemas` + `contracts/stages` (workspace build inputs),
  `cargo build --release --package alerter --bin alerter`,
  `alpine:3.20` runtime, `ENTRYPOINT ["/usr/local/bin/alerter"]` (no
  curl/git needed).
- `docker-compose.yml` service `alerter`: build block per convention;
  environment: `FACTORY_WRITER_DATABASE_URL` (same inline composition as
  `:148`), `SALSA_ALERTER_CONFIG_ROOT: /srv/repo`, optional
  channel/threshold vars pass-through (`${VAR:-}` style only for
  non-secrets; the webhook URL, when used, arrives via `.env`);
  volumes: `../..:/srv/repo:ro` and `alerter-alerts:/var/lib/salsa/alerts`;
  healthcheck: marker-file probe (§12.7), `interval: 2s`, `timeout: 3s`,
  `retries: 30`; `depends_on: postgres: condition: service_healthy`;
  `networks: [control-plane]`; **no ports**. New named volume
  `alerter-alerts` under the top-level `volumes:` key. Operator docs: one
  README section naming the volume path of `alerts.jsonl` and the
  `docker compose exec alerter tail` / `docker run --rm -v` read recipe.
- Smoke: extend operator instructions (exit note), not `smoke.sh`
  (keeping the ticket's compose footprint minimal); AC5 is proven by
  `docker compose build alerter && docker compose up -d alerter` +
  healthy state.

### 12.10 Test matrix and commands (implementation ticket)

Unit (always-on): condition derivation per check from typed inputs;
threshold boundary cases (== vs >); spend fraction rounding
(`spent >= fraction * ceiling` on `f64`, with an exact-boundary case);
state machine fired/suppress/reminder/recovery; journal replay incl.
malformed interior line, truncated final line, missing file; event
golden-line/key-order; config matrix defaults + each validation failure;
redaction of URL-bearing errors.

Integration (always-on, offline): boot regression spawning
`CARGO_BIN_EXE_alerter` with unreachable DB URL (§5 pattern) asserting
marker file + survival; webhook test against a `127.0.0.1:0` listener
asserting payload bytes, timeout behavior, and that no alerts-sink file
is created; local-sink default test (env = DB URL only) asserting
`alerts.jsonl` receives the fired line.

Integration (`#[ignore]`d, disposable-PostgreSQL marker per
`crates/README.md:115-152`): broken-chain fixture (§11) → `chain_broken`
fired; queue fixtures via the `runs_postgres.rs` harness → depth +
unreadable fired; spend row + low fraction → `daily_spend_warning`
fired; **no-write proof** — an `INSERT` attempted through the alerter's
pool fails with `read-only transaction`; recovery E2E (condition cleared
→ one `recovered`).

Live-stack evidence (exit note): healthy intervals quiet over several
cycles; three fired lines via transient env lowering (AC2); compose
build/up/healthy transcript.

Commands (from `crates/`): `cargo fmt --check`;
`cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test --workspace`; gated suites via
`SALSA_TEST_*_DATABASE_URL… cargo test -p alerter -- --ignored`;
ajv suite from `contracts/tests` (`npm test`).

### 12.11 Remediation-row edits (implementation ticket, same commit)

Rows 2.12 (line 60) and 3.5 (line 69) only: Status → `REMEDIATED
(pending re-audit)`; evidence column rewritten in the row-1.5/1.6 style
(§1) citing the alerter crate, the three fired alert JSON lines, the
dedup test, the compose service health, and the exit note path. No other
character of that file changes.

## 13. Escalations

None. No frozen API, locked path, dependency rule, no-write constraint,
or credential requirement is violated by the specification above. The
single surfaced judgment call is §7's write-prohibition mechanism
(`default_transaction_read_only=on` on the existing `factory_writer`
credential, in lieu of a new database role that would require DDL outside
this ticket's authority); its approval or substitution is part of the
§14 disposition.

## 14. Approval

- [ ] **Operator/architect approval of this implementation specification
  (§12) and the §7 credential disposition.** SALSA-3-20-02 must not start
  until this box is checked in an approval record (this file or the
  established approval channel).

Prepared by the SALSA-3-20-01 builder at ref `feeb373`.
