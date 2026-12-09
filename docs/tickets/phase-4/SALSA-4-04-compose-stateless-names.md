# SALSA-4-04 — Compose stateless-name rebrand, stateful identifiers pinned (B3)

**Sprint:** 4 · **Priority:** P2 · **Effort:** M · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete)

**Depends on:** SALSA-4-03 (plan chain B2 → B1 → B3; SALSA-4-02's env
seam provides the path defaults this ticket flips). Touches
`infra/compose/docker-compose.yml`, `infra/compose/README.md`.

**Spec basis:** `docs/mambo-rebrand-plan.md` §B3, including its
**default posture: keep stateful identifiers, rename only
cosmetic/stateless ones**; the FAB→SALSA volume precedent ("pre-rename
volume; holds the P1 evidence chain — never recreate").

## 1. Why

The compose file still says `name: salsa-control-plane`, defaults the
Restate node name to `salsa-control-plane`, and mounts in-container
paths under `/var/lib/salsa` and `/var/log/salsa`. But two of those
identifiers key durable state: `postgres-data` holds the evidence
chain and `restate-data` holds durable execution state, and renaming
the compose project re-keys volume lookups while changing the Restate
node name on existing state is risky. The FAB→SALSA rename already
set the precedent — the volumes are still `fab-control-plane_*` on
purpose. This ticket rebrands exactly what is stateless and pins, with
explicit keys and comments, what is not.

## 2. Required change

1. **Pin before rename.** Verify every volume in
   `infra/compose/docker-compose.yml` carries an explicit external
   `name:` key (the `fab-control-plane_*` names stay — precedent
   comment preserved). Only after every stateful lookup is pinned by
   explicit name may the compose project `name:` change to
   `mambo-control-plane`.
2. **Restate node name stays.** `--node-name
   ${RESTATE_NODE_NAME:-salsa-control-plane}` keeps its default on
   this (existing-state) deployment; add a comment marking it a
   pre-rename identifier on existing state, same discipline as the
   volumes. New deployments may set `RESTATE_NODE_NAME` to a MAMBO
   name; this ticket does not flip the default.
3. **Container paths via the B2 env seam.** Move
   `/var/lib/salsa/{checkouts,alerts,backups}`, `/var/log/salsa`, and
   the alerter readiness file `/var/lib/salsa/alerts/alerter-ready`
   to `/var/lib/mambo/…` / `/var/log/mambo` by changing the volume
   mount targets and the corresponding `MAMBO_*` env values together
   (the data lives in the volumes, not the path names — discovery
   must verify every moved path is volume-backed or ephemeral before
   flipping it; any path holding host-side state it cannot verify is
   left alone and reported).
4. **Stateless service/container display names** carrying `salsa`
   move to `mambo`; Restate *service* names are unbranded Rust
   handler names and are explicitly not touched (no Restate service
   rename needed, per the plan).
5. **Documentation** in `infra/compose/README.md` updated in the same
   ticket, including a short "pre-rename identifiers kept on purpose"
   table (volumes, Restate node name) so the next rename does not
   re-litigate this.

**Blast radius:** CRITICAL for data if misapplied — `postgres-data`
(evidence chain) and `restate-data` (durable execution) must survive
byte-identically; the rename itself is cosmetic. **Rollback:** revert
the compose file and restart; because stateful identifiers were never
changed, rollback cannot orphan a volume. The acceptance gate below
makes the no-data-loss proof explicit.

## 3. Acceptance criteria

1. [ ] `docker compose config` resolves every volume to the same
   external name before and after the change (captured in the
   deliverable report).
2. [ ] After an operator-verified `down`/`up` cycle on the renamed
   project: the evidence chain verifies clean (`mambo verify-chain`),
   Restate resumes durable state, and no new/empty volume was
   created.
3. [ ] Restate node-name default is unchanged
   (`salsa-control-plane`), with the pre-rename comment in place.
4. [ ] All renamed container paths are proven volume-backed or
   ephemeral in the deliverable report; the alerter readiness probe
   and backup/checkout paths work at the new locations.
5. [ ] `infra/compose/README.md` documents the kept pre-rename
   identifiers.
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Renaming, recreating, or migrating any volume (`fab-control-plane_*`
  external names are permanent on this deployment).
- Changing the Restate node name on existing state, or any Restate
  service name.
- Env-var *reader* changes (done in SALSA-4-02) or binary/scripts
  (SALSA-4-03).
- Plane-A names (SALSA-4-07); anything in `infra/plane-b/*` (locked).
- Data migration of any kind.

## 5. Permitted new dependencies

None.
