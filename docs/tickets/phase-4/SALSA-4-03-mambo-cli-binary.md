# SALSA-4-03 — `mambo-cli` crate and `mambo` binary with `salsa` alias (B1)

**Sprint:** 4 · **Priority:** P1 · **Effort:** M · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete)

**Depends on:** SALSA-4-02 (env fallback first, per the plan's
dependent chain B2 → B1 → B3). Touches `crates/salsa-cli/` (renamed),
`crates/Cargo.toml`, `crates/Cargo.lock`,
`docs/operations/submitting-work.md`, `infra/compose/README.md`,
`crates/orchestration/scripts/*.sh`,
`infra/compose/planning-endpoint-entrypoint.sh`, compose service
definitions that invoke the binary.

**Spec basis:** `docs/mambo-rebrand-plan.md` §B1 and §B11 (closed by
this ticket); gap-ledger #34 (merge ≠ deploy — service binaries are
baked into images at build time; the restart/redeploy must be planned
explicitly, not assumed); plan ground rule 3 (compatibility before
cutover — the `salsa` alias is the dual-accept window).

## 1. Why

The brand is locked: the CLI binary is `mambo`. Today the crate is
`crates/salsa-cli` with `[[bin]] name = "salsa"`, and every runbook,
script, entrypoint, and the operator's muscle memory invoke `salsa
<verb>`. This is also the surface that closes B11: the website build
guide advertises `mambo publish --target local --dry-run`, and until
this ticket lands that command describes a future interface, not the
shipping one — public copy must not imply a `mambo` binary exists
today. After this ticket it does.

## 2. Required change

1. **Crate rename.** `crates/salsa-cli/` → `crates/mambo-cli/`;
   package `name = "mambo-cli"`; `[[bin]] name = "mambo"`; update the
   workspace member list in `crates/Cargo.toml` and `crates/Cargo.lock`;
   update every workspace-internal reference to the crate/package
   name.
2. **`salsa` alias for one release.** Ship a second `[[bin]] name =
   "salsa"` (thin alias over the same entrypoint — or a symlink in
   the image if discovery finds that cleaner), so every existing
   invocation keeps working for the dual-accept window. The alias is
   removed one release later by a separate future ticket.
3. **Literal assertions.** Update the literal `"salsa"` binary-name
   assertions in the renamed crate's `main.rs` tests to `"mambo"`;
   add coverage that the alias invocation behaves identically for at
   least one representative verb.
4. **Docs and scripts in the same ticket:** every doc and script that
   invokes `salsa <verb>` moves to `mambo <verb>` —
   `docs/operations/submitting-work.md`, `infra/compose/README.md`,
   `crates/orchestration/scripts/*.sh`,
   `infra/compose/planning-endpoint-entrypoint.sh`, and compose
   service commands. Historical reports, tickets, and
   evidence-chain-referenced text are untouched (ground rule 2).
   Locked paths are untouched (their mentions belong to SALSA-4-07 /
   SALSA-4-08).
5. **Redeploy obligation (gap #34).** Merging this does not deploy
   it: the ticket's deliverable report must name the affected images
   and the explicit operator rebuild/restart step, and the post-merge
   validation is a live `mambo --help` (and `salsa --help` via the
   alias) inside the rebuilt containers.
6. **B11 closure note.** Record in the deliverable report that B11 is
   closed by this ticket: `mambo publish <request-id> [--target
   local|github] [--dry-run]` is now the shipping interface the
   website guide describes (verb shipped by SALSA-2-13 / SALSA-3-06 /
   SALSA-3-08; only the binary name was the gap).

**Blast radius:** HIGH — compose services, entrypoints, CI, operator
muscle memory, and every runbook invoke the binary; requires image
rebuilds and redeploy. **Rollback:** the `salsa` alias means every
pre-rename invocation still works even while the rename is live;
full rollback is one `git revert` plus the same image
rebuild/restart step in reverse. No data or durable state involved.

## 3. Acceptance criteria

1. [ ] `cargo build -p mambo-cli` produces a `mambo` binary; `mambo
   --help` works; no crate named `salsa-cli` remains in the
   workspace.
2. [ ] The `salsa` alias invocation is byte-for-byte
   behavior-identical for a representative verb set (test-proven),
   and is documented as deprecated, removal one release later.
3. [ ] No tracked doc or script outside `docs/tickets/`,
   `docs/reports/`, locked paths, and other historical records
   invokes `salsa <verb>` (verified by `rg`; the enumeration and its
   justified exceptions go in the deliverable report).
4. [ ] The deliverable report names affected images and the operator
   rebuild/restart step; post-merge, `mambo --help` succeeds inside
   each rebuilt service container (operator-verified, gap #34).
5. [ ] B11 closure is recorded in the deliverable report.
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Removing the `salsa` alias (one release later, separate ticket).
- Compose project / Restate node / volume / container-path renames
  (SALSA-4-04), GitHub surfaces (SALSA-4-05), branch prefixes
  (SALSA-4-06), stage markers and plane-A (SALSA-4-07), locked docs
  (SALSA-4-08).
- Any edit to `.lockedfiles`-protected paths.
- Rewriting historical ticket/report/escalation text that mentions
  `salsa` commands (immutable history, ground rule 2).
- Website copy changes.

## 5. Permitted new dependencies

None.
