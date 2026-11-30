# SALSA-3-23 exit note — Backup/DR: off-VM database backups with verified restore

Builder exit note for the implementation commit. Discovery
(`SALSA-3-23-discovery.md`, commit `77b8083`) froze the design; the
architect's GO ACCEPTED message satisfied the discovery §17 approval
box and ruled on all three §16 escalations (dispositions recorded in
§5 below). Everything here was built against that frozen spec; no
deviation was needed.

## 1. What was built

**Producer — new `crates/backup` crate** (no new Cargo dependencies;
all deps already in the workspace graph):

- `config.rs` — env surface: `SALSA_BACKUP_ADMIN_DATABASE_URL`
  (required, secret), `SALSA_BACKUP_DIR` (default
  `/var/lib/salsa/backups`), `SALSA_BACKUP_INTERVAL_SECS` (21600),
  `SALSA_BACKUP_RETAIN_VERIFIED` (7),
  `SALSA_BACKUP_COMMAND_TIMEOUT_SECS` (1800); URL parsing to `PG*`
  env; secret redaction on every log/error path.
- `dump.rs` — `pg_dump --format=custom --file=… --dbname=factory` and
  `pg_restore --exit-on-error --dbname=<scratch>` as argv vectors (no
  shell), credentials via env only (`env_clear` + `PG*`),
  `kill_on_drop`, outer timeout.
- `scratch.rs` — `salsa_backup_verify_<uuid7>` naming;
  `ensure_scratch_name()` guard that refuses to CREATE/DROP `factory`,
  any unprefixed name, overlong or non-`[a-z0-9_]` names (the
  architect's §5.3 constraint), enforced in code and unit-tested;
  create/drop/sweep of leftover scratch DBs; single-connection lazy
  admin pool.
- `manifest.rs` — `salsa-backup-manifest.v1` JSONL
  (`schema,at,status,filename,size_bytes,sha256,error`; status ∈
  `verified|dump_failed|verification_failed`), O_APPEND single-line
  writes, tolerant reader (skips malformed/foreign lines, errors on
  missing/empty-of-records).
- `retention.rs` — pure plan + enforce: keep newest N verified; never
  delete the only verified dump; `verification_failed` files older
  than the newest verified are pruned; `dump_failed` records have no
  files; manifest itself never deleted; unreadable manifest = no-op.
- `lib.rs` — the attempt pipeline: sweep → dump to `.tmp-*` →
  sha256/size over persisted bytes → restore into scratch →
  `evidence::verify_chain` must return `Clean` → atomic rename →
  manifest append → retention (only after a recorded outcome).
  Publication ordering guarantees a dump file never exists in final
  name without its manifest record following.
- `main.rs` — interval loop, SIGTERM/SIGINT, `/tmp/backup-ready`
  readiness marker written before the first DB call, unrecorded-record
  retry buffer, one redacted JSON cycle line.

**Consumer — alerter fourth check (same commit, per the plan's
consumer-coordination rule), strictly additive:**

- `checks/backup.rs` (new) — filesystem-only reader of
  `manifest.jsonl` (local struct; the alerter does **not** depend on
  the backup crate); conditions `backup_stale` (no verified record, or
  newest verified strictly older than
  `SALSA_ALERTER_BACKUP_MAX_AGE_SECS`, default 86400) and
  `backup_verification_failed` (latest attempt not verified);
  missing/unreadable manifest → `check_failed:backup`.
- `event.rs` `Check::Backup` + condition consts; `checks/mod.rs`
  assemble wiring; `config.rs` two new knobs; `main.rs` runs the check
  synchronously each cycle. **Untouched:** `channel.rs`, `state.rs`
  (dedup/reminder/recovery engine), `checks/{chain,queue,spend}.rs`,
  all frozen schemas.

**Infra:** `infra/compose/Dockerfile.backup` (alerter template +
`postgresql16-client`); `docker-compose.yml` backup service (superuser
URL confined to this one service, host bind mount
`${SALSA_BACKUP_HOST_DIR:?…}:/var/lib/salsa/backups`, readiness
healthcheck, depends_on postgres healthy) and alerter additions (same
mount read-only + two env pass-throughs); `infra/compose/README.md`
backup section.

**Docs:** `docs/operations/backup-restore.md` runbook — restore
procedure (roles-first ordering caveat), RPO = 6 h documented, **RTO
left as an operator-fill placeholder** to be measured during the
drill, drill checklist, staleness-tightening note for servers (~2×
interval), security-posture section.

## 2. Test evidence

From `crates/` at the implementation commit:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — green; backup: 11 unit + 2 boot + 6
  manifest + 8 retention offline tests; alerter: 39 unit (7 new
  backup-check tests incl. the age==threshold boundary) + 2 boot + 5
  postgres-harness offline + 12 engine tests (tri-state regression for
  the backup check; offline staleness E2E fired→dedup→recovered from a
  real manifest file).
- Gated suites on a throwaway `postgres:16` (127.0.0.1:15990, roles
  created per `postgres-init/01-roles.sh`, torn down after):
  `cargo test -p backup -p alerter -- --ignored` — green. Covers the
  AC1 round trip (seed chained evidence → dump → restore → clean chain
  on the restored copy), deliberate dump corruption detected
  (`verification_failed`, `pg_restore` nonzero), broken source chain
  refused, scratch sweep, and retention across real attempts (AC5);
  plus the alerter's four gated engine tests.
- ajv suite (`contracts/tests`): green (no schema changed; the
  manifest is code-owned per discovery §7).
- `docker compose config` with dummy env: parses; backup service,
  mounts, and healthcheck render as specified. No live stack
  interaction of any kind.
- Offline boot regression (SALSA-3-16 shape): backup boots with no
  database, writes the readiness marker before any DB call, records an
  honest `dump_failed` manifest line, exits cleanly on SIGTERM;
  alerter boot test now expects **four** `check_failed:*` fired alerts
  offline.

## 3. AC coverage

| AC | Status |
|---|---|
| AC1 round-trip gated test (incl. corrupted dump) | **Met** (gated suite, §2) |
| AC2 live verified backup on the host bind mount | **Operator-owned** (live deploy; §4) |
| AC3 restore drill + measured RTO | **Operator-owned** (§4; runbook §5 has the checklist, RTO placeholder) |
| AC4 staleness check demonstrated in three states | **Test-covered** (offline fired/dedup/recovered E2E + tri-state regression); the *live* demonstration is operator-owned (§4) |
| AC5 retention verified by test | **Met** (8 offline invariant tests + gated retention-over-real-attempts test) |
| AC6 compose service healthy + offline boot regression | **Partially met**: offline boot regression green, compose config validated; `build && up -d` against the live stack is operator-owned (§4) |
| AC7 DoD + ajv green | **Met** (§2) |
| AC8 exit note with failure-domain before/after | **Met** (§6) |

## 4. Operator-owned remainder

1. Set `SALSA_BACKUP_HOST_DIR` in `.env` to a host directory outside
   the VM failure domain; `docker compose build backup alerter &&
   docker compose up -d backup alerter`.
2. Confirm the first live verified backup: `manifest.jsonl` line with
   `"status":"verified"` + dump file listing (completes AC2).
3. Run the restore drill per runbook §5 on a scratch target, record
   the measured RTO in runbook §2 (completes AC3).
4. Demonstrate the staleness alert live (lower
   `SALSA_ALERTER_BACKUP_MAX_AGE_SECS` temporarily or point the
   manifest path at an empty directory; watch fired → recovered)
   (completes the live half of AC4).

## 5. Approvals and recorded concessions

- **§17 approval:** the architect's GO ACCEPTED message (verifying
  discovery commit `77b8083`) is the approval of record for this
  implementation.
- **Superuser URL (discovery §5.3 / §16.1) — APPROVED with
  constraints, recorded here as an explicit enterprise-hardening
  concession:** the postgres superuser URL is confined to the backup
  service's environment only (never the alerter, never any other
  service), used exclusively for the prefix-scoped scratch-DB
  lifecycle and the pg_dump read; the factory-name guard is enforced
  in code (`scratch.rs::ensure_scratch_name`) and unit-tested. The
  enterprise shape is a dedicated `CREATEDB` role; out of W2 scope
  because `postgres-init` is locked and live DDL is operator-only.
- **`docs/operations/` path (discovery §14.2 / §16.2) — CONFIRMED** as
  a ticket-scoped exception to the phase-3 reports-only rule, limited
  to exactly `docs/operations/backup-restore.md`.
- **Defaults (discovery §10.2 / §16.3) — APPROVED as proposed**
  (interval 21600 s, staleness 86400 s, retention 7); the runbook
  carries the server-tightening note (~2× interval).

## 6. Failure-domain analysis: E3-09 before/after (AC8)

**Before this ticket**, the E3-09 VM reset destroyed the Docker VM and
everything inside it — including `postgres-data`, i.e. the entire
factory database (evidence chain, ratification queue, spend ledger,
CAS artifacts — discovery §3 proved all stores live in the one
database). Recovery was only possible because that incident happened
to leave an external SQL snapshot; nothing guaranteed one existed.

**After this ticket**, every verified dump lives on a **host bind
mount outside the VM failure domain**, each one proven restorable
*before* being counted (restore + clean `verify-chain` against the
restored copy). A repeat of E3-09 would destroy only the work
committed since the newest verified backup — **bounded by the
documented RPO of 6 hours** (one backup interval, runbook §2) — and
staleness of that guarantee is itself alarmed (`backup_stale`,
default 24 h, with the server-tightening note). Restate state and
container images remain reconstructible and out of scope (ticket §4,
proven during E3-09 recovery).

## 7. Live acceptance (operator ops, 2026-11-30)

Performed by the architect in the sanctioned ops lane after the
ff-merge of `feaee62` (discovery) + `697c5a4` (implementation);
independent DoD from the worktree: fmt clean, clippy clean,
**758 passed / 0 failed** (+37 over the 721 baseline), AJV suites
71+71+48+5 green.

- **AC2 (live backup):** `SALSA_BACKUP_HOST_DIR=/Users/mariog/Work/salsa-backups`
  set; `backup` + `alerter` images built and deployed. First cycle at
  boot: `status=verified`, dump
  `factory-20261130T233625Z-01a22ed1193d7744a0d6ad05437cb1cc.dump`
  (511753 bytes, sha256 `630597bc…3631d4`) landed on the **host**
  filesystem with a matching `salsa-backup-manifest.v1` record —
  outside the Docker VM failure domain that E3-09 wiped.
- **AC3 (restore drill):** throwaway postgres:16.6-alpine on
  127.0.0.1:15997 (never the live stack; ports 15990–15996 left to
  builders), init roles created, `pg_restore --exit-on-error` OK,
  `salsa verify-chain --json` →
  `{"status":"clean","records_checked":5,"last_seq":5}`. Wall clock
  **2 s**; RTO recorded in runbook §2/§5 with the VM-provisioning
  caveat. Drill container removed.
- **AC4 (live staleness alert):** with
  `SALSA_ALERTER_BACKUP_MAX_AGE_SECS=1`, `backup_stale` fired
  (`age_secs:86, max_age_secs:1`, newest-verified timestamp in
  detail); restoring the default produced `recovered`. The alert log
  also captured an unplanned honest cycle: `check_failed:backup`
  fired at alerter boot (manifest not yet created by the first backup
  cycle) and recovered one tick later — fail-closed behavior observed
  live, unprompted.
- **AC6 (deployment):** both services healthy under
  `docker compose ps`; alerter holds only the read-only mount and the
  writer URL; the superuser URL is confined to the backup service env
  (concession §5 upheld in the deployed topology).

The evidence chain now has an off-VM, verified, alarmed backup lane:
gap #36 is closed for the deployed laptop topology.
