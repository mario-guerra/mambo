# SALSA-3-23 discovery: backup/DR — source-verified specification

Plan member SALSA-3-23-01 (discovery-only gate for SALSA-3-23,
"Backup/DR: off-VM database backups with verified restore"). **Target
ref:** `31f36b87719fd3b3942b96cb804adf2c9d7b5fae` (branch
`build/salsa-3-23`); every `file:line` citation below is verified at
this ref. This report is the single permitted artifact of this member;
no production code, manifest, compose, configuration, migration,
grant, or runbook change is made here. Implementation is **DEFERRED
UNTIL SALSA-3-23-01 approval** by the architect/operator (§16).

Verdict up front: **GO — no blocking escalation.** The evidence-chain
verification seam is an importable async library function; every
factory-resident store (including the CAS artifact table and its
`BYTEA` content) lives inside the single `factory` PostgreSQL database
and is therefore covered by one logical dump; the alerter's check
registry admits a purely additive fourth check without touching the
three existing checks, the channels, the frozen `salsa-alert.v1`
event bytes, or journal replay; and no new Cargo dependency is
required. Two judgment calls are explicitly surfaced for approval:
the scratch-database credential (§5.3) and the ticket-granted
`docs/operations/` write path (§14.2).

---

## 1. Binding inputs audited at the target ref

- Parent ticket: `docs/tickets/phase-3/SALSA-3-23-backup-dr.md` —
  backup binary with interval `pg_dump`, host-bind-mounted dump
  directory, scratch-database restore verification through the
  evidence library seam ("not by shelling out to the CLI"),
  machine-readable per-attempt manifest, retention keep-last-N-verified
  with never-delete-the-only-verified (§2.1); alerter fourth check:
  backup staleness with the same dedup/reminder/recovery machine
  (§2.2); compose service + Dockerfile with postgres client tools +
  host bind mount, alerter mounts it read-only, offline boot per the
  SALSA-3-16 lesson (§2.3); backup binary read-only toward every
  factory store except the scratch verification database it creates
  and drops (§2.4); restore runbook at
  `docs/operations/backup-restore.md` with RPO/RTO (§2.5); no
  secret/model literals, all knobs from env (§2.6). AC1–AC8 (§3);
  out of scope: PITR/WAL, cloud storage, encryption at rest, Restate/
  image backup, automated restore, changes to the alerter's existing
  three checks or channels (§4). Permitted new dependencies: **none**
  (§5 — "tokio, serde/serde_json, sqlx, sha2 are all already
  workspace dependencies. `pg_dump`/`pg_restore` and the postgres
  client enter via the service's Docker image, not via Cargo").
- Scope authority: `docs/tickets/phase-3/SCOPE.md:47-59` — Amendment
  A4 (2026-11-30, operator-approved) makes Backup/DR W2 item 1.
  Incident record: `docs/reports/phase-3/escalations.md:318-363`
  (E3-09 — the 2026-11-30 Docker VM reset destroyed every factory
  store; "no backup existed anywhere; `infra/` contains no dump or
  export tooling"). Gap row: `docs/enterprise-gap-ledger.md:45`
  (row 36).
- Rules of engagement: `docs/tickets/phase-3/README.md:11-47` — one
  commit, no trailers, DoD = fmt/clippy/test from `crates/` + ajv
  suite from `contracts/tests`; "deliverable reports go in
  `docs/reports/phase-3/`". The runbook path tension with that rule is
  §14.2.
- `.lockedfiles` re-read in full at this ref (14 globs):
  `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
  `docs/architecture/adr/*`,
  `docs/architecture/reference-architecture.md`, `docs/critiques/*`,
  `docs/tickets/phase-1/*`, `.agent/workflows/*`,
  `.github/workflows/*`, `infra/plane-b/*`,
  `infra/plane-b/sudoers.d/*`, `.lockedfiles`, `.gitignore`,
  `AGENTS.md`. **Neither `infra/compose/*`, `crates/**`,
  `docs/operations/*`, nor `docs/reports/phase-3/**` is locked.**
  `.gitignore` *is* locked — consequence in §10.3.
- Precedent reports: `docs/reports/phase-3/SALSA-3-20-discovery.md`
  (the alerter's binding specification §12) and
  `docs/reports/phase-3/SALSA-3-20-exit-note.md` (what actually
  landed; the gated-suite activation on a throwaway postgres:16 at
  `127.0.0.1:15990`).
- Workspace: `crates/Cargo.toml:1-22` — 18 members, resolver `"3"`,
  workspace lints `unsafe_code = "forbid"` (`crates/Cargo.toml:29-30`).

## 2. Seam 1 — evidence-chain verification against a restored copy

**The exact function the backup binary calls.**
`pub async fn verify_chain(pool: &PgPool) -> Result<ChainVerification, EvidenceError>`
(`crates/evidence/src/lib.rs:459`). It opens one transaction and sets
`REPEATABLE READ READ ONLY` (`lib.rs:460-463`), walks
`evidence_records` in `seq` order recomputing every hash
(`lib.rs:469-477`), then checks the `chain_head` cursor
(`lib.rs:509-526`). Verdict types:
`ChainVerification::{Clean { records_checked, chain_head }, Broken(ChainBreak)}`
(`lib.rs:35-40`), `ChainHead` (`lib.rs:28-31`), `ChainBreak`
(`lib.rs:45-48`), `ChainBreakReason::{SequenceGap,
PreviousHashMismatch, RecordHashMismatch, ChainHeadMismatch}` with
stable wire strings (`lib.rs:52-69`). Errors:
`EvidenceError::{InvalidEnvelope, Runtime, Database, StaleResolution,
ConflictingConsumption}` (`lib.rs:73-87`).

**The wrapper the backup binary must NOT call:**
`verify_chain_database_url` (`lib.rs:531-535`) builds its own
current-thread runtime and `block_on`s (`with_database_url`,
`lib.rs:567-583`) — calling it inside the backup binary's Tokio
runtime would panic. The alerter already consumes the async seam
directly (`crates/alerter/src/checks/chain.rs:18-22`:
`evidence::verify_chain(pool).await`); the backup binary does the
same.

**Connection the seam needs:** any `sqlx::PgPool` whose role can
`SELECT` from `evidence_records` and `chain_head` in the **restored
scratch database**. The backup binary builds that pool from its admin
URL (§5.3) retargeted at the scratch database name (retarget-by-path
precedent: `crates/alerter/tests/alerter_postgres.rs:65-81`). No
other table is needed: verification touches only `evidence_records`
and `chain_head` (`lib.rs:469-477, 509-512`).

**Restored-data requirement:** `verify_chain` requires the
`chain_head` singleton row and all `evidence_records` rows to be
present and mutually consistent — exactly what a single `pg_dump` run
guarantees, because one `pg_dump` exports one database-wide snapshot
(one serializable transaction), so `evidence_records` and `chain_head`
can never be dumped out of sync with each other.

**Importability:** `evidence` is a plain library crate already
imported by `alerter` (`crates/alerter/Cargo.toml:13`) and `runs`;
the new backup crate adds `evidence = { path = "../evidence" }` and
calls `evidence::verify_chain(&pool).await`. Compatibility risk: none
— read-only consumer of a stable public API.

## 3. Full-coverage proof: every factory store is in the one dump

**CAS artifacts live inside the factory database.** The artifact
store is the `artifacts` table with `content BYTEA NOT NULL`
(`crates/artifact-store/migrations/0001_artifact_store.sql:1-3`);
reads/writes go through `ArtifactStore` over a `PgPool`
(`crates/artifact-store/src/lib.rs:96-165`, INSERT at 119-128,
SELECT at 142-149). There is no filesystem or object-store leg.
**Ticket §4's condition is met: CAS rows are included in the dump;
nothing further is required.**

**Complete table census** (every `CREATE TABLE`/`CREATE VIEW` in every
migration at this ref), and the registry proving `salsa migrate`
applies all of them to the single database:

| Store | Objects | Migration |
|---|---|---|
| evidence chain | `chain_head`, `evidence_records`, `mint_audit`, `attribution` | `crates/evidence/migrations/0001_evidence_store.sql:3,12,25,29` |
| CAS artifacts | `artifacts` | `crates/artifact-store/migrations/0001_artifact_store.sql:1` (+ `0002_operator_provenance.sql`) |
| intake | `intake_records`, `intake_dispatches` | `crates/intake/migrations/0001_intake_records.sql:19,43` (+ `0002`) |
| approvals | `approvals` | `crates/approvals/migrations/0001_approvals.sql:1` |
| model gateway | `model_gateway_attribution`, `model_gateway_input_artifact_attribution`, `model_gateway_daily_spend` | `crates/model-gateway/migrations/0001:1,16`, `0002:7` |
| gh credentials/publication | `credential_mints`, `credential_revocation_outcomes`, `credential_audit` (view), `publication_records`, `credential_dispositions` | `crates/gh/migrations/0001_credential_audit.sql:18,33,49,63,74` (+ `0002`) |
| orchestration | `execution_operations`, `execution_claims` | `crates/orchestration/migrations/0001_execution_state.sql:17,36` |

`salsa migrate` applies exactly these eleven migration files
(`crates/salsa-cli/src/migrate.rs:15-55`) to one database — the URL
resolved from `FACTORY_WRITER_DATABASE_URL`, whose compose value is
`.../postgres:5432/factory` for every service
(`infra/compose/docker-compose.yml:66,97,148,177,213`). A
`pg_dump` of database `factory` therefore covers **every**
factory-resident store. Outside PostgreSQL, per E3-09's loss
inventory (`escalations.md:327-334`), only Restate state and
container images were lost — both reconstructible and explicitly out
of scope (ticket §4, proven during E3-09 recovery).

**One restore-side caveat for the runbook (not a gap):** a
single-database `pg_dump` does not emit `CREATE ROLE`. The dump's
`GRANT`s reference `factory_writer`/`factory_migrate`, which the
postgres image's first-boot init scripts create
(`infra/compose/postgres-init/01-roles.sh:9-13`, mounted at
`docker-compose.yml:14`). Restore into a fresh stack therefore works
because initdb runs `01-roles.sh` before any restore; the runbook
must order "bring up postgres (roles created) → restore".

## 4. pg_dump format decision and client tooling

**Decision: custom format, `pg_dump --format=custom`** (restore tool:
`pg_restore`), compressed by `pg_dump`'s built-in default (custom
format compresses with zlib by default — no external gzip step, no
pipeline to break atomicity). Rationale over plain format:

1. Built-in compression satisfies the ticket's "compressed dump"
   (§2.1) in one process with no shell pipeline.
2. `pg_restore --exit-on-error` gives an unambiguous non-zero exit on
   a corrupted/truncated archive (the custom format carries an
   internal TOC and per-block structure; plain-format `psql` replay
   can partially succeed silently).
3. The verification leg (restore into scratch) and the operator
   restore leg (runbook) use the identical artifact and tool.

**Exact commands frozen for implementation** (argument vectors — no
shell, §5.2):

- Dump: `pg_dump --format=custom --file=<tmp-path> --dbname=factory`
  (connection via `PG*` env, §5.2).
- Verify-restore:
  `pg_restore --exit-on-error --dbname=<scratch> <dump-path>`
  (as the admin role, §5.3 — ownership and grants restore verbatim
  because both factory roles exist on the same server, §3).

**Client tooling in the image:** the runtime stage of every service
image is `alpine:3.20`
(`infra/compose/Dockerfile.alerter:12`,
`Dockerfile.verify-chain:11`); none installs postgres tools today.
`Dockerfile.backup` follows the `Dockerfile.alerter` template
(`Dockerfile.alerter:1-15`: rust:1.85-alpine builder, `COPY crates` +
contract dirs, `cargo build --release --package <p> --bin <b>`,
alpine runtime, ENTRYPOINT) **plus one runtime-stage line**:
`RUN apk add --no-cache postgresql16-client` — the Alpine 3.20
package that ships `pg_dump`/`pg_restore`/`psql` v16, matching the
server `postgres:16.6-alpine` (`docker-compose.yml:5`; pg_dump
requires client ≥ server major). No Cargo dependency is involved
(ticket §5). The exact package name is confirmed at image build in
the implementation phase; if Alpine 3.20 were to lack it, the fallback
is the `postgres:16.6-alpine` image itself as runtime base — still a
Dockerfile-only change.

## 5. Process execution, secrets, and database authority

### 5.1 Execution seam

`tokio::process::Command` with `kill_on_drop(true)` wrapped in
`tokio::time::timeout`. The `process` feature is already compiled
into the locked tokio 1.x graph (`crates/gh/Cargo.toml:29`,
`crates/stage-runner/Cargo.toml:20`) — enabling it on the backup
crate is an additive feature on a locked version, not a new
dependency (the ratified SALSA-3-20 precedent,
`SALSA-3-20-discovery.md` §6). Argument-vector spawning with explicit
env and stderr capture + redaction is the established pattern
(`crates/gh/src/gitwork.rs:42-79` — hermetic env, secret scrubbed
from stderr; bounded-deadline kill-and-reap precedent:
`crates/sandbox/src/runner.rs:72-110`). Timeout knob:
`SALSA_BACKUP_COMMAND_TIMEOUT_SECS` (§10.2); on expiry the child is
killed, reaped, and the attempt is recorded as failed (§7).

### 5.2 Secret handling

The database URL never enters argv (argv is visible to `ps`/procfs).
The backup binary parses its URL and passes connection parameters to
`pg_dump`/`pg_restore` via the libpq environment variables `PGHOST`,
`PGPORT`, `PGUSER`, `PGPASSWORD`, `PGDATABASE` set on the child's
environment only (env-borne secret precedent:
`gitwork.rs:58-61`). Every error string is passed through the
redaction discipline before logging (`crates/alerter/src/config.rs:
223-233` `redact()` precedent; the backup crate implements the same
secret-substring replacement over its own URL set).

### 5.3 Database authority (judgment call, surfaced for approval)

Only two roles exist, both plain `LOGIN` roles with no `CREATEDB`
(`infra/compose/postgres-init/01-roles.sh:9-13`; `factory_migrate`
additionally gets `USAGE, CREATE ON SCHEMA public`). **`factory_writer`
does not suffice** for the scratch lifecycle: `CREATE DATABASE`/`DROP
DATABASE` require `CREATEDB` or superuser. Granting `CREATEDB` to any
existing role is DDL against the live server — outside this ticket's
authority (ticket §2.4: "no migrations"; postgres-init scripts run
only on first initdb of an empty volume, so editing them cannot
affect the live stack).

**The existing admin seam is the postgres superuser**, whose password
already lives in `.env` and is already consumed by compose
(`docker-compose.yml:9`:
`POSTGRES_PASSWORD: ${POSTGRES_SUPERUSER_PASSWORD:?...}`). The gated
test harness convention likewise drives scratch-database create/drop
through an admin URL (`crates/README.md:146-152`
`SALSA_TEST_ADMIN_DATABASE_URL=postgres://postgres:...`;
`crates/alerter/tests/alerter_postgres.rs:108-118` CREATE,
`:144-156` `DROP DATABASE ... WITH (FORCE)` + `pg_database` residue
check).

**Decision:** the backup service receives one env URL,
`SALSA_BACKUP_ADMIN_DATABASE_URL =
postgresql://postgres:${POSTGRES_SUPERUSER_PASSWORD}@postgres:5432/factory`
(inline composition precedent: `docker-compose.yml:66`), used for all
four legs: `pg_dump` of `factory` (read-only by construction of
pg_dump), scratch `CREATE DATABASE`, `pg_restore` + `verify_chain`
pool against the scratch, and scratch `DROP DATABASE`. Read-only
discipline toward the factory store is enforced in code: the binary's
only statements against a non-scratch database are pg_dump's own, and
its SQL surface is limited to `CREATE DATABASE`/`DROP DATABASE`/
`pg_database` lookups addressed to names carrying the
`salsa_backup_verify_` prefix, with a factory-name guard
(`ensure_not_factory` precedent,
`crates/model-gateway/tests/ledger_postgres.rs:33-41` — ungated
regression coverage at `:196-198`). A least-privilege alternative — a
dedicated `CREATEDB` role — requires operator-executed DDL on the
live server; as in SALSA-3-20 §7, that is an approval-time
disposition on this report, not something the builder may invent.

## 6. Scratch-database lifecycle

- **Naming/collision safety:**
  `salsa_backup_verify_<pid>_<uuidv7-simple>` — unique, ≤ 63 bytes,
  `[a-z0-9_]` (test-harness grammar precedent:
  `alerter_postgres.rs:55-62`; `uuid 1.29.3` is workspace-locked —
  `crates/alerter/Cargo.toml:23`).
- **Create:** admin connection to the maintenance DB,
  `CREATE DATABASE <name>` (precedent `alerter_postgres.rs:113-116`;
  owner defaults to the admin role — ownership is irrelevant to a
  verification-only database that is dropped minutes later).
- **Restore:** `pg_restore --exit-on-error --dbname=<name>` (§4).
- **Verify:** `PgPool` on the admin URL retargeted at `<name>`;
  `evidence::verify_chain(&pool).await`; outcome recorded in the
  manifest (§7). `Clean{..}` = verified; `Broken(_)` or restore
  failure = verification failed.
- **Drop:** close the pool, then `DROP DATABASE <name> WITH (FORCE)`
  (terminates stragglers — precedent `ledger_postgres.rs:154-157`),
  then assert absence via `pg_database` (`ledger_postgres.rs:159-167`).
- **Cleanup failure:** a failed drop is logged (redacted) and the
  attempt's manifest record is still written with its true
  verification outcome; at the start of **every** cycle the binary
  sweeps and drops any leftover database matching
  `salsa_backup_verify_%` (crash-safe self-healing; the prefix plus
  factory guard makes the sweep unable to address any real store).
- **Connection mode:** all lifecycle SQL runs on a short-lived admin
  connection; the verification pool is bounded by
  `acquire_timeout(10 s)` (precedent `crates/alerter/src/lib.rs:33-44`).

## 7. The manifest contract (producer: backup binary; consumer: alerter)

**Encoding:** append-only JSONL at `<backup dir>/manifest.jsonl`, one
compact JSON object per attempt, serde-owned schema
`salsa-backup-manifest.v1` — the code-owned versioned-schema precedent
of `salsa-alert.v1` (`crates/alerter/src/event.rs:10,66-74`; no
file is added to locked `contracts/schemas/*`). Field declaration
order is the stable wire order:

```json
{"schema":"salsa-backup-manifest.v1",
 "at":"<RFC3339 UTC — attempt completion time, producer clock>",
 "status":"verified|dump_failed|verification_failed",
 "filename":"factory-20261130T163000Z-<uuid>.dump" | null,
 "size_bytes":123456 | null,
 "sha256":"<64 hex>" | null,
 "error":"<pre-redacted reason>" | null}
```

- **Pre-artifact dump failure** (`pg_dump` failed/timed out before a
  durable artifact existed): `status="dump_failed"`,
  `filename`/`size_bytes`/`sha256` all `null`, `error` set — the
  explicit representation the plan requires.
- **`verification_failed`:** the dump file exists and is published
  (filename/size/sha256 set) but restore or chain verification
  failed; `error` carries the redacted reason (e.g. the
  `ChainBreakReason` wire string, `evidence/src/lib.rs:52-69`).
- **`verified`:** all fields set, `error` null.

**Filename grammar:**
`factory-<UTC compact timestamp>-<uuidv7-simple>.dump` — sortable,
collision-free, no secret content.

**Publication ordering (atomicity discipline):**

1. `pg_dump` writes to `<backup dir>/.tmp-<final-name>` (same
   filesystem → rename is atomic).
2. SHA-256 computed by streaming the **persisted** temp-file bytes
   (`sha2`/`hex`, the canonical digest precedent
   `crates/artifact-store/src/lib.rs:185-191`); size from file
   metadata.
3. Scratch restore + verification run **against the temp file**.
4. Atomic `rename` to the final filename (commit point: a file with a
   final name is always complete).
5. Manifest line appended with `OpenOptions::append` + single
   `writeln!` + flush (per-line append precedent:
   `crates/alerter/src/state.rs:170-197` `Journal::append`).
6. **Manifest-write failure:** the dump file stays on disk, the error
   is logged, and the attempt is re-recorded on the next cycle's
   append attempt; retention (§8) only ever considers *recorded*
   records, so an unrecorded dump is never counted and never pruned
   as "verified".

**Reader/writer concurrency:** single writer (one backup process),
O_APPEND single-write lines. The alerter reads the whole file
per cycle; a torn final line (concurrent append) parses as malformed
and is skipped, falling back to the previous parseable record —
the identical malformed-line discipline as the alerter's own journal
replay (`state.rs:220-243`). A manifest with **zero** parseable
records is "unreadable" (§9). Timestamp authority: the producer's UTC
clock (`chrono::Utc::now`); producer and consumer share the same VM
clock, and the staleness threshold (hours) dwarfs any skew.
**Compatibility policy:** the consumer accepts only
`schema == "salsa-backup-manifest.v1"`; records with any other value
count as malformed (rejected toward alerting, never silence).

## 8. Retention algorithm and invariant

Env: `SALSA_BACKUP_RETAIN_VERIFIED = N` (validated ≥ 1; default 7).
After each attempt's manifest append:

1. Build `V` = manifest records with `status="verified"` whose files
   still exist in the backup dir, newest-first by `at`.
2. Keep set `K` = the first `min(N, |V|)` entries of `V`.
3. Delete a dump file **iff** all of: it is referenced by some
   manifest record; it is not in `K`; `|V| > 1`; and it is not the
   newest verified dump. Failed-verification dump files are deleted
   once strictly older than the newest **verified** dump.
4. `manifest.jsonl` itself is never deleted or rewritten.

**Invariant (to be enforced by test):** after any retention pass,
(a) the newest verified dump file always exists; (b) if `|V| ≥ 1`
then at least one verified dump file exists; (c) no file is deleted
unless a *durably recorded* manifest line references it (an
in-flight, unrecorded dump is untouchable); (d) a directory with
only unverified/failed dumps loses nothing newer than the newest
verified dump (vacuously: nothing, since no verified dump exists —
retention is a no-op when `|V| ≤ 1`). Test matrix in §13.

## 9. Additive alerter integration (the fourth check)

**Registry mechanics at this ref.** One cycle builds a `CycleInput`
with one `Result` per check (`crates/alerter/src/checks/mod.rs:40-45`),
runs the checks concurrently (`crates/alerter/src/main.rs:161-165`
`tokio::join!`), and `assemble` (`checks/mod.rs:111-143`) converts
each into per-condition `Observation`s via `push_check`
(`checks/mod.rs:55-93`): success → underlying conditions +
`check_failed:<check>` inactive; failure → every underlying condition
`Unknown` (state preserved) + `check_failed:<check>` active with the
pre-redacted error. The state machine is check-agnostic — it keys on
condition strings only (`state.rs:66-137` `observe`; engine
`state.rs:270-330`), and the journal/channel layers see only
`AlertEvent`s (`event.rs:66-74`; `channel.rs:35-41`).

**The additive change set (frozen for implementation):**

| Surface | Change | Why it is additive |
|---|---|---|
| `event.rs:47-53` `Check` enum | new variant `Backup` (wire `"backup"`), new condition consts `BACKUP_STALE`, `BACKUP_VERIFICATION_FAILED`, `CHECK_FAILED_BACKUP` | existing variants/consts and the `salsa-alert.v1` key order (`event.rs:66-74`) are untouched; existing event bytes are byte-identical |
| `checks/backup.rs` (new) | filesystem-only check: read + parse manifest, derive conditions | no database pool involved; cannot affect the three DB checks |
| `checks/mod.rs:40-45` | `CycleInput` gains `pub backup: Result<BackupReading, String>` | struct literal updates confined to the alerter crate and its tests |
| `checks/mod.rs:95-105` | `underlying_keys` gains the `Backup` arm | exhaustive-match extension, crate-internal |
| `checks/mod.rs:111-143` | `assemble` pushes the backup conditions after spend | ordering of the first three checks unchanged |
| `config.rs` | two new env knobs (§10.2), parsed with the `from_vars` discipline (`config.rs:96-199`) | defaults keep every existing deployment valid |
| `main.rs:161-165` | fourth member in `tokio::join!`; cycle-log `checks` object (`main.rs:177-188`) gains `"backup"` | the cycle log is operator telemetry, not a frozen contract |
| `tests/boot.rs` | offline-boot assertion extended: `check_failed:backup` fires alongside the existing three | tests are not frozen contracts; the extension is additive |

**Untouched:** `channel.rs` (both channels, selection, delivery),
`state.rs` (machine, journal format, replay), the three existing
check modules `checks/{chain,queue,spend}.rs`, every existing
condition key, the `salsa-alert.v1` schema/key order, and the
read-only pool (`lib.rs:33-44`). Dedup/reminder/recovery for the new
conditions comes for free from the condition-keyed machine. This
satisfies ticket §2.2 ("same dedup/reminder/recovery state machine")
and §4 ("no changes to the alerter's existing three checks or
channels") simultaneously — the shared plumbing rows above extend the
registry without altering any existing check's semantics, events, or
channel behavior.

**Condition semantics (ticket §2.2 mapping):**

| Ticket trigger | Condition | Detail payload |
|---|---|---|
| newest **verified** record older than threshold, or a readable manifest with zero verified records | `backup_stale` (Active) | `newest_verified_at` (or null), `age_secs` (or null), `max_age_secs` |
| newest record's verification failed (`dump_failed` or `verification_failed`) | `backup_verification_failed` (Active) | `at`, `status`, `error`, `filename` |
| manifest missing or unreadable (no parseable record) | `check_failed:backup` (Active — fires/reminds/recovers like any condition, exactly the "fire when missing/unreadable" the ticket demands) | `error` |

A fresh+verified newest record ⇒ all three Inactive ⇒ ordinary
recovery on clearing. The check is pure filesystem: offline boot
(§11) is unaffected, and a down database cannot mask backup staleness.

## 10. Compose topology, Dockerfile.backup, host bind mount

### 10.1 Host bind mount — the failure-domain requirement

E3-09's lesson is explicit: named volumes live inside the Docker VM
disk (`escalations.md:327-348`; the pre-rename volume warnings at
`docker-compose.yml:237-241`). A **bind mount to a host path** is the
only compose construct in use that stores bytes on the host
filesystem outside the VM disk image; the existing bind-mount
precedents are `./postgres-init:/docker-entrypoint-initdb.d:ro`
(`docker-compose.yml:14`) and `../..:/srv/repo:ro`
(`docker-compose.yml:68,105,190`).

**Decision:** the host directory arrives via `.env` as
`SALSA_BACKUP_HOST_DIR`, consumed fail-closed
(`${SALSA_BACKUP_HOST_DIR:?set SALSA_BACKUP_HOST_DIR in .env}` — the
`:?` secret-precedent at `docker-compose.yml:9-11`). No default: a
relative default inside the repo would strand dump files in the
worktree, and `.gitignore` is locked (§1) so no ignore rule can be
added — a required absolute host path avoids both problems and forces
the operator to make the off-VM placement decision explicitly
(documented in the runbook).

### 10.2 Service definitions (frozen for implementation)

New service `backup` (template: the `alerter` block,
`docker-compose.yml:168-197`):

- `build: { context: ../.., dockerfile: infra/compose/Dockerfile.backup }`.
- Environment:
  - `SALSA_BACKUP_ADMIN_DATABASE_URL: postgresql://postgres:${POSTGRES_SUPERUSER_PASSWORD}@postgres:5432/factory` (§5.3),
  - `SALSA_BACKUP_DIR: /var/lib/salsa/backups` (container mount point),
  - non-secret `${VAR:-}` pass-throughs (alerter precedent,
    `docker-compose.yml:179-187`): `SALSA_BACKUP_INTERVAL_SECS`
    (default **21600** — 6 h; this default **is the documented RPO**),
    `SALSA_BACKUP_RETAIN_VERIFIED` (default 7, ≥ 1),
    `SALSA_BACKUP_COMMAND_TIMEOUT_SECS` (default 1800, ≥ 1).
- Volumes: `${SALSA_BACKUP_HOST_DIR:?...}:/var/lib/salsa/backups`
  (read-write; the only writable mount).
- Healthcheck: readiness-marker file probe
  (`test: ["CMD", "test", "-f", "/tmp/backup-ready"]` — the
  planning-endpoint marker precedent, `docker-compose.yml:107-109`),
  2s/3s/30 like the alerter (`docker-compose.yml:192-197`).
- `depends_on: postgres: condition: service_healthy`;
  `networks: [control-plane]`; **no ports**; **no named volume**.

Alerter service additions (two lines, both additive):
`${SALSA_BACKUP_HOST_DIR:?...}:/var/lib/salsa/backups:ro` under
`volumes:` (ticket §2.3's read-only mount — read-only enforcement by
compose, provable with `docker compose exec alerter touch …` failing)
and the `${VAR:-}` pass-throughs for the two new alerter knobs:
`SALSA_ALERTER_BACKUP_MANIFEST_PATH` (default
`/var/lib/salsa/backups/manifest.jsonl`) and
`SALSA_ALERTER_BACKUP_MAX_AGE_SECS` (default **86400** — 4× the
default RPO, > one missed cycle; validated ≥ 1). Deployment coupling:
after this ticket, the alerter service requires
`SALSA_BACKUP_HOST_DIR` in `.env` — same `.env` edit the backup
service needs anyway; recorded in the README section and runbook.

`infra/compose/README.md` gains a backup section (alerter-section
precedent at `README.md:149-190`).

### 10.3 Locked-path consequences

`infra/compose/docker-compose.yml`, `Dockerfile.*`, and `README.md`
match no `.lockedfiles` glob (§1; SALSA-3-20 edited all three under
the same reading). `.gitignore` is locked and is NOT edited — dumps
never land inside the repository because the host dir is explicit and
absolute (§10.1), and tests write dumps only under
`CARGO_TARGET_TMPDIR` (inside already-ignored `target/`).

## 11. Backup binary: boot, scheduling, health, offline semantics

Boot order per the SALSA-3-16/E3-08 lesson (canonical shape:
`crates/intake/src/bin/intake-server.rs:25-35`; alerter rendition:
`crates/alerter/src/main.rs:19-104`): parse/validate env → build
multi-thread runtime → `runtime.enter()` → construct resources →
write `/tmp/backup-ready` **before any database contact** →
`block_on` the loop. Scheduling: `tokio::time::interval` with
`MissedTickBehavior::Delay`, non-overlapping cycles, SIGTERM/SIGINT
stop after the current cycle and remove the marker
(`main.rs:112-143` precedent). One redacted structured JSON log line
per cycle.

**Offline boot semantics (the health claim):** the marker means
"booted and scheduling", never "a fresh verified backup exists". With
an unreachable database the process stays up and healthy; each cycle
records an honest `status="dump_failed"` manifest line (§7), which is
precisely what makes the **alerter** fire `backup_stale` /
`backup_verification_failed` — freshness is asserted by the monitor,
not by the producer's healthcheck. This is the ticket §2.3 offline
boot regression plus the "never falsely assert a fresh verified
backup" requirement, by construction.

**Failure policy:** each attempt is independent; any leg's failure
(dump, restore, verify, drop) is recorded and the loop continues.
The binary never exits on attempt failure (the `verify-chain`
service's exit-on-failure loop, `docker-compose.yml:149-162`, is a
log, not the pattern here).

## 12. Dependency diff (no-new-dependency proof)

Prospective `crates/backup/Cargo.toml` — every entry already in the
locked graph at the exact resolved version:

| Dependency | Already locked via |
|---|---|
| `evidence` (path) | workspace member (`crates/Cargo.toml:12`) |
| `tokio` 1, features `rt-multi-thread, macros, time, signal, process` | `process` via `gh/Cargo.toml:29`, `stage-runner/Cargo.toml:20`; rest via alerter (`alerter/Cargo.toml:20`) |
| `sqlx` 0.8.6 `postgres, runtime-tokio` | every DB crate (`alerter/Cargo.toml:19`) |
| `serde`/`serde_json` | workspace-wide (`alerter/Cargo.toml:17-18`) |
| `chrono` 0.4.45 `serde` | `alerter/Cargo.toml:12` |
| `sha2` 0.10.9 / `hex` 0.4.3 | `artifact-store/Cargo.toml:12-13`, evidence, gh, intake |
| `uuid` 1.29.3 `v7` | `alerter/Cargo.toml:23` (dev), intake |

The alerter crate itself gains **no** new dependency (the backup
check is std-filesystem + serde). `crates/Cargo.lock` changes only
mechanically (one `[[package]] backup` entry). Ticket §5 satisfied.
`pg_dump`/`pg_restore` enter via `Dockerfile.backup` (§4), exactly as
the ticket prescribes.

## 13. Test strategy (future matrix — none implemented here)

Conventions: the disposable-database harness is normative
(`crates/README.md:115-152`); reference implementations
`crates/model-gateway/tests/ledger_postgres.rs` (factory guard :33,
FORCE-drop :154-157, residue :159-167) and
`crates/alerter/tests/alerter_postgres.rs` (full lifecycle :105-160).
Gated suites run against a **throwaway `postgres:16` container on
`127.0.0.1`, ports 15990–15996** (SALSA-3-20 exit-note precedent:
port 15990, roles created per `01-roles.sh`, container removed after
the run); **the live stack on 15432 is never touched**, and no test
ever addresses a database named `factory`.

Unit (always-on, offline):
- Manifest: serialization golden line/key order; round trip; the
  three statuses; pre-artifact `dump_failed` null-field form;
  unsupported `schema` rejected; malformed interior line skipped;
  truncated final line skipped; missing manifest = unreadable; zero
  parseable records = unreadable.
- Retention (pure function over a manifest + simulated directory):
  zero verified (no-op); exactly one verified (never deleted, any N);
  N=1 with many verified (only newest kept); failed attempts
  interleaved (never counted as verified; failed files pruned only
  when older than the newest verified); unrecorded file untouched;
  missing referenced file tolerated.
- Alerter backup check: fresh-verified ⇒ all inactive; stale by
  boundary (age == threshold vs >); newest-failed ⇒
  `backup_verification_failed`; missing/unreadable ⇒
  `check_failed:backup`; config defaults + validation failures for
  the two new knobs.
- Scratch-name grammar + factory-guard regression (ungated, per
  `ledger_postgres.rs:196-198`).

Integration (always-on, offline):
- Backup-binary boot regression: `CARGO_BIN_EXE_backup` clone of
  `crates/alerter/tests/boot.rs` (:37 `CARGO_BIN_EXE_alerter`, :38
  `env_clear`, ChildGuard :26-33, marker deadline :58-70) with an
  unreachable URL (`postgres://…@127.0.0.1:1/void`): marker appears
  before any DB contact, survival, SIGTERM removes it; the first
  cycle appends an honest `dump_failed` manifest record.
- Alerter boot regression extended: the existing offline boot test
  additionally observes `check_failed:backup` fired (manifest path in
  the scratch dir, absent).
- Publication-ordering test with a stubbed dump step: temp name until
  rename; sha256 over persisted bytes; manifest line only after
  rename.

Integration (`#[ignore]`d, marker string `requires a disposable
PostgreSQL (SALSA_TEST_*_DATABASE_URL)`):
- **AC1 round trip:** provision scratch "source" DB, apply the
  evidence migration, seed chained records through `EvidenceStore`
  (`evidence/src/lib.rs:150`), run the backup library's
  dump→restore→verify pipeline into a second scratch DB ⇒ manifest
  `verified`, `verify_chain` Clean against the restored copy; then
  corrupt the dump file bytes ⇒ `pg_restore --exit-on-error` fails ⇒
  manifest `verification_failed` (corruption detected).
- Scratch cleanup after success, after verification failure, after a
  command timeout; leftover-sweep drops a planted
  `salsa_backup_verify_*` database; cleanup-failure is reported not
  fatal.
- Alerter staleness E2E: fresh manifest quiet → threshold lowered ⇒
  `backup_stale` fired → dedup suppression → restored freshness ⇒
  one `recovered`.
- These gated suites additionally require `pg_dump`/`pg_restore`
  (major ≥ 16) on `PATH` — documented in the suite header; the tools
  gate exactly like the database env vars.

Commands the implementation must run green (from
`/Users/mariog/Work/fab-wt/salsa-3-23/crates`): `cargo fmt --check`;
`cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test --workspace`; gated:
`SALSA_TEST_*_DATABASE_URL=… cargo test -p backup -p alerter -- --ignored`;
ajv suite: `cd contracts/tests && npm test`; compose syntax:
`docker compose config` with dummy env (no stack mutation). Live
deploy, the live verified backup, the restore drill (RTO
measurement), and the live alerter staleness demo (AC2, AC3, AC4's
live half, AC6's live half) are **operator-only** phases after merge.

## 14. Prospective modified-file inventory and locked-path audit

This discovery commit touches only the first row. Everything else is
**DEFERRED UNTIL SALSA-3-23-01 approval**.

| Path | Change | `.lockedfiles` match? |
|---|---|---|
| `docs/reports/phase-3/SALSA-3-23-discovery.md` | **this report (sole file of this commit)** | No |
| `crates/backup/` (new: `Cargo.toml`, `src/{main,lib,config,manifest,dump,scratch,retention}.rs`, `tests/{common/,boot.rs,manifest.rs,retention.rs,backup_postgres.rs}`) | new crate | No |
| `crates/Cargo.toml` | add `"backup"` member | No |
| `crates/Cargo.lock` | mechanical member addition | No |
| `crates/alerter/src/{event,config,main}.rs`, `src/checks/{mod.rs,backup.rs}`, `tests/{boot.rs,engine.rs?}` | additive fourth check (§9), same commit as the producer (consumer-coordination rule) | No |
| `infra/compose/Dockerfile.backup` | new (alerter template + postgres16-client) | No |
| `infra/compose/docker-compose.yml` | `backup` service + alerter ro-mount/env (additive) | No |
| `infra/compose/README.md` | backup operator section (additive) | No |
| `docs/operations/backup-restore.md` | new runbook (§14.2) | No |
| `docs/reports/phase-3/SALSA-3-23-exit-note.md` | new exit note | No |

**Not touched:** `contracts/schemas/*`, `contracts/tests/*` (locked —
both manifest and alert schemas stay code-owned);
`infra/compose/postgres-init/*` (no role change, §5.3); any migration
directory (no DDL — ticket §2.4); `.gitignore` (locked, §10.3);
`crates/alerter/src/{channel,state}.rs` and
`checks/{chain,queue,spend}.rs` (frozen behavior, §9);
`crates/evidence/**` (read-only consumer); `config/*`;
`docs/audit/remediation-plan-2026-11-29.md` (rows 3.9/3.10 already
carry DEFERRED/REMEDIATED dispositions at `remediation-plan:72-73`;
no row is assigned to this ticket, so the same-commit flip exception
does not engage); `docs/enterprise-gap-ledger.md` row 36 (auditor/
operator-owned).

### 14.2 The `docs/operations/` write path (surfaced for approval)

`docs/tickets/phase-3/README.md:38-40` names
`docs/reports/phase-3/` as the only builder-writable docs path (plus
the remediation-row exception). The ratified SALSA-3-23 ticket
explicitly requires `docs/operations/backup-restore.md` (ticket
header "Touches … `docs/operations/` (new backup-restore runbook
only)"; §2.5) — a more specific, later, operator-ratified instruction
(Amendment A4, `SCOPE.md:47-59`). Reading the ticket as a ratified
exception scoped to this one file is the consistent interpretation
(precedent: the README itself records ticket-scoped exceptions);
architect approval of this report is requested as the explicit
confirmation. `docs/operations/` matches no `.lockedfiles` glob, and
the runbook will leave RTO as an operator-fill placeholder measured
during the drill (RPO = the configured interval default, §10.2).

## 15. Producer-to-consumer flow (end to end, with failure states)

```text
tokio interval tick (SALSA_BACKUP_INTERVAL_SECS, Delay)
  -> sweep leftover salsa_backup_verify_* databases          [§6]
  -> pg_dump -Fc (argv; PG* env secrets; timeout, kill+reap) [§4,§5]
       | failure/timeout -> manifest {status:"dump_failed",
       |                    filename/size/sha256: null}      [§7]
  -> .tmp file persisted -> sha256 over persisted bytes      [§7.2]
  -> CREATE DATABASE salsa_backup_verify_<pid>_<uuid>        [§6]
  -> pg_restore --exit-on-error into scratch
  -> evidence::verify_chain(&scratch_pool)                   [lib.rs:459]
       Clean -> rename .tmp -> final; manifest "verified"
       Broken/restore-fail -> rename; manifest
                              "verification_failed" + error
  -> DROP DATABASE … WITH (FORCE) (failure: logged, swept next cycle)
  -> retention pass over recorded verified records           [§8]

alerter cycle (unchanged cadence)
  -> checks::backup::run(manifest_path)   [filesystem only]
       no file / zero parseable records -> check_failed:backup ACTIVE
       newest parseable record failed    -> backup_verification_failed
       newest verified age > threshold
         or no verified record           -> backup_stale ACTIVE
       fresh verified                    -> all three INACTIVE
  -> existing Engine::process: fired/reminder/recovered,
     journal pending→ack, selected channel                  [state.rs:323]
```

## 16. Escalations and judgment calls

No blocking escalation. No frozen API, locked path, dependency rule,
no-write constraint, or schema is violated by this specification.
Surfaced for approval-time disposition (not builder-inventable):

1. **§5.3** — the backup service runs on the postgres superuser URL
   (the only existing credential with scratch create/drop authority),
   with code-level discipline + factory-name guard + prefix-scoped
   DDL, in lieu of a new `CREATEDB` role that would require
   operator-executed DDL on the live server.
2. **§14.2** — the ticket-granted `docs/operations/backup-restore.md`
   write path versus the phase-3 README's reports-only rule.
3. **§10.2 defaults** — RPO default 21600 s (6 h), staleness
   threshold default 86400 s, retention default 7: operator knobs,
   all env-overridable; approval of this report fixes the defaults.

## 17. Approval

- [ ] **Architect/operator approval of this implementation
  specification (§§4–13) and the dispositions in §16.** The
  implementation member (single builder commit, producer + alerter
  consumer together per the consumer-coordination rule) must not
  start until this box is checked in an approval record.

Prepared by the SALSA-3-23-01 builder at ref `31f36b8`.
