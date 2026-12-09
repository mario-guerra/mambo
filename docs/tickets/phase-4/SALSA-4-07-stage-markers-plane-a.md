# SALSA-4-07 — Stage I/O marker rename and plane-A names + image repin (B7)

**Sprint:** 4 · **Priority:** P2 · **Effort:** M · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete; **additionally gated on explicit T3
operator approval for the locked workflow files — see Required change
item 1**)

**Depends on:** SALSA-4-03, **plus a T3 operator approval this ticket
is gated on**: `.agent/workflows/*` is `.lockedfiles`-protected, and
the marker rename is unshippable without a synchronized edit to
`.agent/workflows/stage-{code,review,fix}.md`. Touches
`crates/stage-runner/src/adapters.rs`, the three locked stage
workflow files (under the T3 grant only), `contracts/stages/*.v0.json`
skill-hash repins (precedent: the phase-3 A1 extension for
SALSA-3-07), `config/plane-a.toml`, `infra/plane-a/*`.

**Spec basis:** `docs/mambo-rebrand-plan.md` §B7; `.lockedfiles` and
the T3 approval discipline; phase-3 README Amendment A1 extension
(precedent for a scoped, ticket-named grant to edit stage workflow
files and repin their `skill_ref.content_hash` values).

## 1. Why

Code-stage agents navigate by the exact directory names
`.salsa-stage-input` / `.salsa-stage-output`: the names live in
`crates/stage-runner/src/adapters.rs` **and verbatim** in the
T3-locked `.agent/workflows/stage-{code,review,fix}.md`. A rename on
one side only breaks every execution stage — so the change must be
synchronized and must carry an explicit T3 operator approval for the
locked files. The plane-A surface (network/container/ACL names
`salsa-plane-a-*`, `salsa_safe_ports`, `salsa-access.log`, and the
registry image path) is ephemeral per stage run and rides along with
an image rebuild and digest repin.

## 2. Required change

1. **T3 GATE (operator action, not builder work):** before dispatch,
   the operator grants a scoped T3 approval naming this ticket and
   exactly these locked edits: the marker-name strings in
   `.agent/workflows/stage-{code,review,fix}.md` and the consequent
   `skill_ref.content_hash` repins in `contracts/stages/*.v0.json`.
   Without the recorded grant this ticket must not dispatch; with it,
   no other locked edit is permitted.
2. **Synchronized marker rename:** `.salsa-stage-input` →
   `.mambo-stage-input` and `.salsa-stage-output` →
   `.mambo-stage-output`, changed in the same commit in
   `crates/stage-runner/src/adapters.rs` and the three workflow
   files, with the stage contracts' `skill_ref.content_hash` values
   repinned to the edited workflow files. The runner and the
   workflows must never disagree on the names, even transiently —
   single-commit atomicity is the mechanism.
3. **Plane-A rename:** `salsa-plane-a-*` network/container names,
   `salsa_safe_ports` ACL, and `salsa-access.log` move to `mambo`
   equivalents in `infra/plane-a/*`; the sandbox image is rebuilt
   under the registry path `127.0.0.1:5010/mambo/plane-a-sandbox` and
   the new digest is repinned in `config/plane-a.toml`.
4. **Conformance proof:** run the plane-A conformance smoke and a
   full live stage execution (code stage at minimum) against the
   rebuilt image and renamed markers before calling the ticket done —
   this is the one surface where a silent mismatch stops the whole
   execution loop.

**Blast radius:** HIGH for markers (agents navigate by these exact
dir names; a mismatch breaks every execution stage), MEDIUM for
plane-A (digest repin is a config change with conformance smoke).
**Rollback:** single-commit revert restores the old names and the old
content hashes coherently; repin the previous image digest in
`config/plane-a.toml` (the old image remains in the registry). No
durable state involved — markers and plane-A artifacts are per-run
ephemera.

## 3. Acceptance criteria

1. [ ] The recorded T3 grant (scoped to this ticket and the named
   files) is cited in the dispatch record and the deliverable
   report; no locked file outside the grant is touched.
2. [ ] Runner and workflow files agree on the new marker names in one
   commit; `contracts/stages/*.v0.json` hashes verify against the
   edited workflow files.
3. [ ] A live stage execution completes end-to-end using
   `.mambo-stage-input` / `.mambo-stage-output` (operator-verified).
4. [ ] Plane-A conformance smoke passes against the rebuilt image;
   `config/plane-a.toml` pins the new digest under the `mambo`
   registry path; no `salsa-plane-a-*` name remains in
   `infra/plane-a/*`.
5. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Any locked-file edit beyond the exact T3 grant (other
  `.agent/workflows/*` content, `docs/policies/*`, ADRs — SALSA-4-08).
- Any behavioral change to stage workflows beyond the literal marker
  strings (no directive rewording under this ticket's grant).
- Restate, compose, or volume names (SALSA-4-04); `infra/plane-b/*`
  (locked, untouched).
- A dual-marker compatibility window: markers are per-run ephemera
  created and consumed inside one stage execution, so the
  compatibility-before-cutover rule is satisfied by single-commit
  atomicity rather than a dual-accept window — any in-flight stage
  finishes on the image/workflows it started with.

## 5. Permitted new dependencies

None.
