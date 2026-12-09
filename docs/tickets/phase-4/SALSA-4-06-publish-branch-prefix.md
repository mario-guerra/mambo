# SALSA-4-06 — Publish branch prefix `mambo/<request-id>` and `.salsa/` → `.mambo/` (B6)

**Sprint:** 4 · **Priority:** P2 · **Effort:** M · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete)

**Depends on:** SALSA-4-05 (the renamed repo slug/App must be live
before the branch-prefix cutover publishes against them). Touches
`crates/gh/src/publish.rs`, `crates/gh/src/admission.rs`,
`crates/gh/src/gitwork.rs` and `crates/gh/src/check.rs` tests,
`infra/compose/README.md`, `crates/gh` docs.

**Spec basis:** `docs/mambo-rebrand-plan.md` §B6; plan ground rule 3
(compatibility before cutover — publish replays durable facts, so the
old prefix must stay recognized); plan ground rule 2 (existing
branches and evidence records are history, never rewritten).

## 1. Why

Every publication creates a branch `salsa/<request-id>`
(`crates/gh/src/publish.rs`), and admission reads deletion
declarations from `.salsa/deletion-declarations.toml`
(`crates/gh/src/admission.rs`). Publish replays durable facts: an
idempotent re-publish of a pre-rename request must find and reuse its
existing `salsa/*` branch, not create a divergent `mambo/*` twin. And
target repos may carry `.salsa/` declaration files committed before
the rename. Both surfaces therefore need a cutover-with-window, not a
flag-day swap.

## 2. Required change

1. **New publications use `mambo/<request-id>`:** the branch-name
   construction in `crates/gh/src/publish.rs` switches to the new
   prefix for requests that have no existing publication branch.
2. **Replay compatibility:** replay/idempotency logic recognizes an
   existing `salsa/<request-id>` branch as *the* publication branch
   for that request and continues on it — re-publishing a pre-rename
   request must neither fail nor create a `mambo/*` duplicate.
   Test-proven with a fixture of a pre-rename published request.
3. **`.salsa/` → `.mambo/` with a both-paths admission window:**
   admission reads deletion declarations from
   `.mambo/deletion-declarations.toml`, falling back to
   `.salsa/deletion-declarations.toml`; if both exist, fail closed
   with an actionable diagnostic (ambiguous declarations are refused,
   never merged). New factory-written declarations go under
   `.mambo/`. The `.salsa/` fallback is removed one release later by
   a separate future ticket.
4. **Docs:** update the branch-prefix and declaration-path
   documentation in `infra/compose/README.md` and the `crates/gh`
   docs in the same ticket.
5. **Operator note (deliverable report):** enumerate open draft PRs
   and any branch-pattern automation/protection on the target repo
   that references `salsa/*`, so the operator can extend patterns to
   cover both prefixes for the window.

**Blast radius:** MEDIUM — open draft PRs and branch-pattern
automation/protection referencing `salsa/*`; a replay bug would break
idempotent re-publish of pre-rename requests. **Rollback:** revert
the commit; pre-rename branches were never touched, and any `mambo/*`
branches created in the interim remain valid publication branches
that the reverted code simply will not create more of (replay of
those specific requests would need the fix-forward, so prefer
fix-forward over revert once a `mambo/*` publication exists — stated
here per the blast-radius/rollback ground rule).

## 3. Acceptance criteria

1. [ ] A new publication creates `mambo/<request-id>`; the full
   publish → admission → merge-eligibility path passes on the new
   prefix.
2. [ ] Replay fixture: a request with an existing `salsa/<request-id>`
   branch re-publishes idempotently onto that branch — no failure, no
   `mambo/*` duplicate (test-proven).
3. [ ] Admission honors `.mambo/deletion-declarations.toml`, falls
   back to `.salsa/deletion-declarations.toml`, and fails closed with
   a named diagnostic when both exist (all three cases test-proven).
4. [ ] Docs updated; the operator note on `salsa/*` PRs and branch
   automation is in the deliverable report in `docs/reports/phase-4/`.
5. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Renaming, rebasing, or deleting any existing `salsa/*` branch or
  rewriting any evidence-chain publication record (immutable
  history).
- Removing the `salsa/*` replay recognition or the `.salsa/`
  admission fallback (one release later, separate ticket).
- GitHub repo/App/config changes (SALSA-4-05).
- Branch-protection or automation changes on the target repo
  (operator acts on the report's enumeration).

## 5. Permitted new dependencies

None.
