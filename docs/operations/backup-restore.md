# Backup and restore runbook (SALSA-3-23)

Operator procedures for the control plane's off-VM database backups:
what the `backup` service produces, how to restore the factory
database from a verified dump, and the restore drill that measures
RTO. Deployment topology and service configuration live in
`infra/compose/README.md` ("Off-VM backups with verified restore").

## 1. What the backup service produces

Every `MAMBO_BACKUP_INTERVAL_SECS` (default **21600 s / 6 h**) the
`backup` service:

1. runs `pg_dump --format=custom` of the `factory` database into a
   temporary file (`.tmp-*`) on the host bind mount
   (`MAMBO_BACKUP_HOST_DIR`, mounted at `/var/lib/mambo/backups`);
2. restores that dump into a throwaway scratch database named
   `mambo_backup_verify_<uuid7>` with `pg_restore --exit-on-error`;
3. runs the evidence-chain verification library against the restored
   copy and requires a **clean** chain;
4. only then renames the temp file to its final name
   (`factory-<utc-timestamp>.dump`) and appends a `verified` record to
   `manifest.jsonl` — a dump without a `verified` manifest record is
   not a backup;
5. drops the scratch database and applies retention (keep the newest
   `MAMBO_BACKUP_RETAIN_VERIFIED` = 7 verified dumps; the only
   verified dump is never deleted).

Failures are recorded honestly: `dump_failed` (pg_dump error, no file
published) or `verification_failed` (restore or chain verification
failed; the dump is still published for forensics but is **not**
counted as a backup). The alerter reads the same `manifest.jsonl`
read-only and raises `backup_stale` / `backup_verification_failed`.

## 2. RPO and RTO

- **RPO: 6 hours** (one interval) under defaults. Worst case, a VM
  loss discards everything written since the newest *verified* dump.
  Tighten `MAMBO_BACKUP_INTERVAL_SECS` to shrink it.
- **RTO (measured 2026-11-30): under 1 minute** for §3 steps 2–4 on a
  throwaway postgres:16.6-alpine container on the backup host (2 s
  wall clock: fresh initdb + roles, `pg_restore` of a 512 KB dump,
  clean `verify-chain`). This excludes re-provisioning the Docker VM
  itself; budget VM reinstall + image pulls on top for a true
  bare-host recovery.

Staleness alerting: the default `MAMBO_ALERTER_BACKUP_MAX_AGE_SECS`
is **86400 s (24 h) — deliberately lax for a laptop deployment that
sleeps**. Server deployments should tighten it to roughly **2× the
backup interval** (e.g. 43200 with the default 6 h interval).

## 3. Restore procedure (fresh stack)

Ordering matters: a single-database `pg_dump` does not emit
`CREATE ROLE`, but its `GRANT`s reference `factory_writer` and
`factory_migrate`. The postgres image's first-boot init script
(`infra/compose/postgres-init/01-roles.sh`) creates those roles, so
**bring up postgres first, then restore**.

1. **Pick the dump.** On the backup host directory, find the newest
   record with `"status":"verified"` in `manifest.jsonl` and confirm
   the file's integrity:

   ```sh
   cd "$MAMBO_BACKUP_HOST_DIR"
   grep '"status":"verified"' manifest.jsonl | tail -1
   shasum -a 256 <filename-from-that-record>   # must equal its sha256 field
   ```

2. **Bring up a fresh postgres** (new VM / new volume) with the same
   `.env` secrets, and wait for health — first boot runs the init
   scripts that create the factory roles:

   ```sh
   cd infra/compose
   docker compose up -d --wait postgres
   ```

3. **Restore into the fresh `factory` database** (created empty by
   initdb; `--clean --if-exists` makes the restore idempotent if
   anything pre-exists):

   ```sh
   docker compose cp "$MAMBO_BACKUP_HOST_DIR/<dump>" postgres:/tmp/restore.dump
   docker compose exec postgres pg_restore --exit-on-error --clean --if-exists \
     --dbname=factory --username=postgres /tmp/restore.dump
   docker compose exec postgres rm /tmp/restore.dump
   ```

4. **Verify the restored chain before serving traffic:**

   ```sh
   docker compose run --rm verify-chain
   ```

   A nonzero exit is fail-closed: do not bring up the rest of the
   stack; investigate the dump and fall back to the previous verified
   dump.

5. **Bring up the remaining services** (`docker compose up -d`) and
   confirm the alerter goes healthy and `backup_stale` recovers after
   the next backup cycle.

## 4. Routine operations

- **Watch backup health:** `backup_stale` or
  `backup_verification_failed` in the alerter channel; cycle logs via
  `docker compose logs backup` (one redacted JSON line per attempt).
- **Trigger an immediate cycle:** `docker compose restart backup`
  (the service backs up once at boot, then on the interval).
- **Free disk:** lower `MAMBO_BACKUP_RETAIN_VERIFIED`; never hand-delete
  the newest verified dump or `manifest.jsonl`.

## 5. Restore drill (operator-owned, measures RTO)

Quarterly, or after any topology change:

1. Start a timer at "VM declared lost".
2. Execute §3 end to end onto a scratch VM or a throwaway compose
   project (never the live stack).
3. Stop the timer when `verify-chain` reports a clean chain on the
   restored database.
4. Record the elapsed time as the RTO in §2 and note the dump
   filename, its sha256, and the drill date below.

| Drill date | Dump | Clean chain? | Measured RTO |
|---|---|---|---|
| 2026-11-30 | `factory-20261130T233625Z-01a22ed1193d7744a0d6ad05437cb1cc.dump` (sha256 `630597bc…3631d4`) | yes — `{"status":"clean","records_checked":5}` | 2 s (restore+verify; see §2 caveat) |

## 6. Security posture (recorded concession)

The backup service holds the postgres **superuser** URL — confined to
that single service's environment, used exclusively for the
prefix-scoped scratch lifecycle (`mambo_backup_verify_*` create /
restore / drop / sweep) and the `pg_dump` read. A code-level guard
(unit-tested) refuses to create or drop anything outside that prefix
and refuses to touch `factory`. The enterprise shape is a dedicated
`CREATEDB` role; that is deferred because `postgres-init` is frozen
and live DDL is operator-only — see the SALSA-3-23 exit note.
