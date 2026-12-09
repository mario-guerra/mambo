# SALSA-4-02 — `MAMBO_*` environment variables with `SALSA_*` fallback (B2 + B4)

**Sprint:** 4 · **Priority:** P1 · **Effort:** L · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete)

**Depends on:** SALSA-4-01 (sequence convention only — no code
coupling; B9 leads the phase per the plan's sequencing). Touches
`crates/*` env readers (orchestration, intake, gh, backup, alerter,
dashboard, model-gateway, stage-runner, sandbox, artifact-store,
evidence, runs, salsa-cli), `infra/compose/docker-compose.yml`,
`infra/plane-a/*`, `infra/compose/README.md`,
`docs/operations/backup-restore.md`, `crates/backup/src/scratch.rs`,
`crates/orchestration/src/lib.rs` (test harness) and sibling crates'
test DB prefixes. The `.github/workflows/rust-ci.yml` portion is
`.lockedfiles`-protected — see Required change item 5.

**Spec basis:** `docs/mambo-rebrand-plan.md` §B2 and §B4 (B4's
scratch/test DB prefix rename is folded in here per the plan: "in the
same ticket as B2"); plan ground rule 3 (compatibility before
cutover).

## 1. Why

Roughly 70 `SALSA_*` environment variables configure every running
service. A missed variable fails closed at boot (intake, backup,
alerter) or silently changes behavior (defaults). The rebrand cannot
flip these names atomically across code, compose, CI, and the
operator's untracked `.env` — so this ticket ships the dual-accept
window the plan's ground rule 3 demands: `MAMBO_*` readers with
`SALSA_*` fallback, a warning on every fallback hit so stragglers are
visible, and migration of the tracked configuration surfaces. Removal
of the fallback happens one release later as a separate future
ticket. The Postgres scratch/test prefixes (B4) ride along because
they are code constants, not stored data.

## 2. Required change

1. **Dual-name env readers.** For every `SALSA_*` variable read in
   `crates/*` (enumerate with
   `rg -o 'SALSA_[A-Z_0-9]+' crates config infra .github | sort -u`
   at discovery), introduce the `MAMBO_*` name as primary with
   `SALSA_*` as fallback. Precedence: if both are set, `MAMBO_*`
   wins. A fallback hit emits a warning naming the old and new
   variable, once per variable per process, so operator logs surface
   every unmigrated name. Implement through one shared helper seam,
   not ~70 hand-rolled lookups.
2. **Secrets handled identically, logged never.** The fallback warn
   for secret-bearing variables (`SALSA_MODEL_GATEWAY_API_KEY`,
   `SALSA_OPERATOR_TOKEN`, `SALSA_ALERTER_WEBHOOK_URL`) names the
   variable only — values never appear in any log, event, or
   diagnostic.
3. **Migrate tracked configuration** to the `MAMBO_*` names:
   `infra/compose/docker-compose.yml`, `infra/plane-a/*`, and the
   documentation of these variables in
   `docs/operations/backup-restore.md` and
   `infra/compose/README.md`.
4. **Operator `.env` migration is an operator action** (the files are
   untracked and hold secrets): the ticket's deliverable report
   includes a one-page migration note (old name → new name table);
   the fallback keeps unmigrated `.env` files working, warned, for
   the whole window.
5. **CI workflow variables** (`SALSA_GITLEAKS_BIN`,
   `SALSA_CARGO_DENY_BIN` in `.github/workflows/rust-ci.yml`) live in
   a `.lockedfiles`-protected path. This ticket does **not** edit
   that file. The fallback keeps CI green on the old names; the
   rename of the workflow file's variables lands under SALSA-4-08's
   batched T3 approval.
6. **B4: Postgres artifact prefixes.** Rename the scratch
   verification DB prefix `salsa_backup_verify_` to
   `mambo_backup_verify_` in `crates/backup/src/scratch.rs` (and its
   documentation in `docs/operations/backup-restore.md`), and the
   test DB prefix `salsa_landed_test_` to `mambo_landed_test_` in the
   `crates/orchestration` test harness and sibling crates. The backup
   janitor's prefix-scoped cleanup must drop stragglers under **both**
   prefixes for the window, so no `salsa_backup_verify_*` orphan is
   left behind.
7. **No removal in this ticket.** The `SALSA_*` fallback and the
   old-prefix janitor sweep are removed one release later by a
   separate future ticket, per ground rule 3.

**Blast radius:** HIGH — a missed variable fails a service closed at
boot or silently changes a default; touches secrets handling.
**Rollback:** the fallback is symmetric protection — reverting the
commit restores pure-`SALSA_*` reads while compose still sets
`MAMBO_*`… so rollback is revert **plus** compose revert in the same
act; both are in the one commit, so a single `git revert` restores a
coherent pre-rename state. No stored data is touched (scratch/test
DBs are created and dropped per run).

## 3. Acceptance criteria

1. [ ] Every `SALSA_*` variable consumed by workspace crates has a
   `MAMBO_*` primary reader with `SALSA_*` fallback; a test proves
   precedence (both set ⇒ `MAMBO_*` wins) and fallback (only old set
   ⇒ old value used, warning emitted).
2. [ ] The fallback warning names old and new variable and never
   contains a value; a test over a secret-bearing variable proves no
   value leakage.
3. [ ] `infra/compose/docker-compose.yml` and `infra/plane-a/*` set
   only `MAMBO_*` names; a full compose boot (operator-verified) comes
   up healthy with zero fallback warnings from tracked config.
4. [ ] `.github/workflows/rust-ci.yml` is byte-identical to its
   pre-ticket state, and CI is green via the fallback.
5. [ ] Scratch/test DB prefixes are `mambo_backup_verify_` /
   `mambo_landed_test_`; the janitor test proves cleanup of orphans
   under both old and new scratch prefixes.
6. [ ] The operator `.env` migration note (old → new table, complete
   against the discovery enumeration) is in the deliverable report in
   `docs/reports/phase-4/`.
7. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Removing the `SALSA_*` fallback or the dual-prefix janitor sweep
  (one release later, separate ticket).
- Editing `.github/workflows/rust-ci.yml` or any `.lockedfiles` path
  (SALSA-4-08, under T3 approval).
- Renaming the CLI binary or crate (SALSA-4-03), compose project /
  node / volume / container-path identifiers (SALSA-4-04), or any
  value (as opposed to name) of any variable.
- Touching the production database name (`factory`, unbranded) or any
  stored data.

## 5. Permitted new dependencies

None.
