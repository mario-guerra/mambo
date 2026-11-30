# SALSA-3-23 — Backup/DR: off-VM database backups with verified restore

**Sprint:** 3 / W2 · **Priority:** P0 · **Effort:** M · **Status:**
MERGED (discovery feaee62 + implementation 697c5a4; live acceptance pending operator ops)

**Depends on:** SALSA-3-20 (the alerter, which gains a backup-staleness
check). Touches `crates/**` (a new backup binary + one new alerter
check), `infra/compose/` (new service, new Dockerfile, host bind
mount), `docs/operations/` (new backup-restore runbook only), and
`docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md` Amendment A4 item 1; enterprise gap ledger
row #36; escalation E3-09 (2026-11-30 Docker VM reset destroyed the
entire live evidence chain — no backup existed anywhere); audit rows
3.9/3.10.

## 1. Why

On 2026-11-30 a Docker Desktop VM reset destroyed every factory store:
evidence chain, CAS artifacts, intake records, approvals, attribution,
Restate state (E3-09). Hash-chaining provides tamper-evidence, not
permanence; the chain's durability claim was never true. The factory's
durable stores live in named volumes inside a single VM disk — one
failure domain. A copy must exist outside that failure domain, its
freshness must be monitored by the factory itself (self-sufficiency
ruling), and restore must be a proven procedure, not a hope.

## 2. Required change

1. A **backup** binary (new workspace crate) that on a fixed interval:
   - takes a logical backup of the factory database via `pg_dump`
     (custom or plain format — discovery decides) against the live
     postgres service, using env-injected connection config;
   - writes the compressed dump to a **host-bind-mounted directory**
     (outside the Docker VM disk failure domain; named volumes are
     explicitly insufficient — that is the E3-09 lesson);
   - **verifies** each dump by restoring it into a scratch database
     (created and dropped by the backup binary on the same server) and
     running the evidence-chain verification through the existing
     library seam (not by shelling out to the CLI) against the
     restored copy;
   - appends a machine-readable **manifest** record per attempt
     (timestamp, dump filename, size, sha256, verification outcome) to
     the backup directory — the seam the alerter reads;
   - enforces a configurable **retention** policy (keep last N
     verified dumps; never delete the only verified dump).
2. The **alerter** (SALSA-3-20) gains a fourth check: **backup
   staleness** — fire when the newest *verified* manifest record is
   older than a configurable threshold, when the manifest is missing
   or unreadable, or when the newest record's verification failed.
   Same dedup/reminder/recovery state machine as the existing checks.
3. Deployment: a compose service following the existing pattern
   (Dockerfile with postgres client tools, env-injected config,
   healthcheck, offline boot regression test per the SALSA-3-16
   lesson); the backup directory is a host bind mount, and the alerter
   mounts it read-only.
4. The backup binary is read-only toward every factory store (no
   tables, no migrations, no writes to the factory database other than
   the scratch verification database it creates and drops).
5. A **restore runbook** at `docs/operations/backup-restore.md`: exact
   restore commands from a manifest entry to a healthy factory,
   documented RPO (backup interval) and RTO (measured during the
   restore drill), and the drill procedure itself.
6. No secret or model-name literals in tracked files; retention,
   intervals, thresholds, and paths come from env.

## 3. Acceptance criteria

1. [ ] A gated test proves the full round trip: seed a scratch
   factory database with chained evidence → dump → restore into a
   second scratch database → chain verification passes against the
   restored copy and detects a deliberately corrupted dump.
2. [ ] The live service produces a verified backup of the real
   factory database on the host bind mount, with a manifest record
   showing verification success (exit note: manifest lines + file
   listing).
3. [ ] **Restore drill performed and documented**: the newest live
   backup restored into a scratch database, `verify-chain` clean
   against it, measured wall time recorded as RTO in the runbook.
4. [ ] Alerter backup-staleness check demonstrated in all three
   states without harming the factory: quiet when fresh, fired when
   the threshold is temporarily set below the backup age (or the
   manifest pointed at an empty directory), recovery on clearing.
   Dedup behavior covered by test.
5. [ ] Retention verified by test: oldest dumps pruned beyond N, the
   only verified dump never deleted.
6. [ ] Compose service healthy (`docker compose build backup && up -d
   backup`); offline boot regression test passes unconditionally; a
   VM-reset rehearsal is NOT required (the bind mount's host-side
   location is evidence enough).
7. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test
   --workspace`; ajv suite green from `contracts/tests`.
8. [ ] Exit note in `docs/reports/phase-3/` including before/after of
   the failure-domain analysis (what E3-09 would have destroyed with
   this ticket in place: everything since the last verified backup,
   bounded by the documented RPO).

## 4. Out of scope

- WAL archiving / PITR, cross-region or cloud storage, encryption at
  rest of dumps (enterprise hardening; ledger row #36 records the
  shape).
- Backing up Restate state or container images (both reconstructible:
  Restate re-registers deployments idempotently; images rebuild from
  the repo — proven during E3-09 recovery).
- CAS artifact backup beyond what lives in the factory database
  (discovery must confirm CAS rows are included in the dump; if they
  are, nothing further).
- Automated restore (the runbook is operator-executed; auto-failover
  is not W2 scope).
- Changes to the alerter's existing three checks or channels.

## 5. Permitted new dependencies

None. Workspace-existing crates only (tokio, serde/serde_json, sqlx,
sha2 are all already workspace dependencies). `pg_dump`/`pg_restore`
and the postgres client enter via the service's Docker image, not via
Cargo.
