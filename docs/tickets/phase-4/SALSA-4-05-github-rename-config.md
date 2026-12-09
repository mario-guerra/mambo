# SALSA-4-05 — GitHub repo and App rename: config updates (B5)

**Sprint:** 4 · **Priority:** P2 · **Effort:** M · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete; **additionally gated on the operator
actions in Required change item 1**)

**Depends on:** SALSA-4-03, **plus two operator actions this ticket
is gated on and must not perform**: the GitHub repository rename and
the GitHub App rename. Touches `config/github-app.v1.toml` →
successor version, `config/test-commands.v1.toml` → successor
version, compose repository-slug default, `crates/gh/src/check.rs`
test fixtures.

**Spec basis:** `docs/mambo-rebrand-plan.md` §B5, including its
sequencing ("GitHub rename first — redirects keep the old slug
working — then config"); the config discipline (versioned config files
change by shipping the next version, not by editing in place).

## 1. Why

The factory publishes to `mario-guerra/salsa` through the GitHub App
`salsa-bot`. Repo slug and App identity are pinned in versioned config
and in compose defaults; slug mismatches fail publish admission
closed. The renames themselves (repo → `mario-guerra/mambo`, App →
`mambo-bot`) are **operator actions** on github.com — a builder cannot
and must not perform them. This ticket is the config half: once the
operator has renamed both, ship the next config versions and fixtures
that point the factory at the new identities.

## 2. Required change

1. **OPERATOR ACTIONS (gate, not work):** the operator renames the
   GitHub repository (old URL redirects keep `mario-guerra/salsa`
   working) and the GitHub App (`salsa-bot` → `mambo-bot`; committer
   identity becomes `mambo-bot[bot]` with the matching
   `users.noreply.github.com` email — future commits carry the new
   author identity, historical commits are untouched). This ticket
   MUST NOT dispatch until the operator records both renames done;
   the ticket performs neither.
2. **Next config versions, per the config discipline:** ship
   `config/github-app.v2.toml` and `config/test-commands.v2.toml`
   with the new repo slug, App name, and bot committer identity
   (`[repositories."mario-guerra/mambo"]`), and point the consuming
   code at the new versions. The v1 files remain in the tree as
   historical versions, unedited.
3. **Compose default:** the repository-slug default (post-SALSA-4-02:
   `MAMBO_REPOSITORY_SLUG`) moves to `mario-guerra/mambo`.
4. **Test fixtures:** update the hardcoded PR URL in
   `crates/gh/src/check.rs` tests to the new slug.
5. **Verification against redirects:** because GitHub redirects the
   old slug, a wrong config can look healthy. The deliverable report
   must include a live check that installation tokens, webhooks, and
   branch protection resolve under the **new** slug/App (operator
   assisted), not merely that old-slug calls still succeed via
   redirect.

**Blast radius:** MEDIUM — installation tokens, webhooks, and branch
protection follow the App; a slug mismatch fails publish admission
closed (safe but blocking). **Rollback:** repoint code at the v1
config files (one revert); GitHub's redirect keeps the old slug
functional in both directions during the window, and the operator can
rename back if the App rename misbehaves.

## 3. Acceptance criteria

1. [ ] Ticket dispatch record shows the operator confirmed both
   GitHub renames before any build step ran.
2. [ ] `config/github-app.v2.toml` and `config/test-commands.v2.toml`
   exist with the new identities; the v1 files are byte-identical to
   their pre-ticket state; code loads the v2 versions.
3. [ ] Compose sets the new slug default; `crates/gh/src/check.rs`
   fixtures use the new PR URL; no tracked non-historical config
   references `mario-guerra/salsa` (rg-verified, exceptions justified
   in the report).
4. [ ] A live publish admission against the renamed repo succeeds
   under the new slug and `mambo-bot[bot]` identity
   (operator-verified), and the new-slug resolution check from
   Required change item 5 is in the deliverable report.
5. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Performing the GitHub repo or App rename (operator actions; the
  ticket is gated on them, it does not do them).
- Editing `config/github-app.v1.toml` or `config/test-commands.v1.toml`
  in place (config discipline: new version files only).
- Branch prefix / `.salsa/` path changes (SALSA-4-06).
- Rewriting historical commits, evidence records, or anything
  referencing the old bot identity (immutable history).
- Webhook or branch-protection reconfiguration beyond what the rename
  itself carries over.

## 5. Permitted new dependencies

None.
