# SALSA-4-08 — Locked-docs rebrand batch under one T3 approval; AGENTS.md rewrite (B8)

**Sprint:** 4 · **Priority:** P2 · **Effort:** M · **Status:**
CUT (superseded by the phase-7 rebrand: MAMBO-7-01/02/03) (dispatch gated: per the phase-4 README, nothing in this
phase dispatches before the phase-3 closure train — SALSA-3-27,
SALSA-3-28, SALSA-3-25 merged — and the launch-blocking pair
SALSA-3-31/SALSA-3-32 complete; **additionally gated on one batched
T3 operator approval covering every locked file named below**)

**Depends on:** SALSA-4-01 through SALSA-4-07 — last in the phase, so
the instructions it rewrites describe the post-rename reality, batched
under one T3 approval per the plan's sequencing ("B8 last, batched
under one T3 approval"). Touches, under the T3 grant only: `AGENTS.md`,
`docs/policies/*`, `docs/architecture/adr/*` (amendment notes),
`docs/architecture/reference-architecture.md`, `docs/critiques/*`
(amendment notes), `.agent/workflows/*` (non-marker prose),
`.github/workflows/rust-ci.yml` (comments + the `SALSA_*` CI env
names deferred from SALSA-4-02), `.gitleaks.toml` (header comment).

**Spec basis:** `docs/mambo-rebrand-plan.md` §B8; gap-ledger #39
(AGENTS.md is stale Phase 1-era instructions, itself T3-locked, owed
a phase-agnostic rewrite — fold the rename into it); the amendment
discipline (ADRs/critiques are frozen records: amendment notes, never
edits); `.lockedfiles` and the T3 approval process.

## 1. Why

Everything functional is renamed by SALSA-4-02…4-07; what remains is
the locked documentary surface. It is LOW blast radius technically
and HIGH procedurally: every file here is `.lockedfiles`-protected,
and several are frozen records whose integrity the evidence chain
leans on. Separately, gap #39 recorded a real incident: the first
sandboxed member read the stale `AGENTS.md`, correctly ruled its
factory ticket a violation of binding repo instructions, and refused
to commit — escalating in 19 s for $0.13. The file needs a rewrite
anyway; this ticket folds the rebrand into that rewrite rather than
spending a T3 approval twice.

## 2. Required change

1. **ONE batched T3 GATE (operator action, not builder work):**
   before dispatch, the operator grants a single T3 approval
   enumerating every locked file this ticket may touch (the list in
   the prelude). Without the recorded grant the ticket must not
   dispatch; with it, no file outside the enumeration is touched.
2. **AGENTS.md rewrite (gap #39 folded in):** replace the Phase 1-era
   file with a phase-agnostic one — the permanent instruction
   hierarchy (stage-supplied ticket is authoritative for scope,
   deliverable paths, and commit subject; the repo file holds only
   invariants: locked files, DoD commands, trailer bans), titled for
   MAMBO, with no phase-numbered ticket/report-path instructions.
   Include the regression hook gap #39 asks for: a check (sandbox
   smoke or admission-side) that the committed instructions do not
   contradict the stage-input contract.
3. **Frozen records get amendment notes, not edits:**
   `docs/architecture/adr/*` (including the `adr/README.md` line
   "SALSA — Software Assembly Line with Supervised Autonomy") and
   `docs/critiques/*` receive a dated rebrand amendment note stating
   the project is now MAMBO and the SALSA text below is the
   historical record — body text is never rewritten. One amendment
   block per file (TKT010 discipline applies to tickets; the same
   single-amendment spirit applies here).
4. **Living locked docs edit in place under the grant:**
   `docs/policies/*` and
   `docs/architecture/reference-architecture.md` update
   product-name prose to MAMBO; policy semantics are untouched —
   this ticket changes no policy, no tier, no rule.
5. **Workflow and scanner comment surfaces:** `.agent/workflows/*`
   non-marker prose mentioning SALSA (marker strings were SALSA-4-07;
   any workflow-content edit here requires the consequent
   `skill_ref.content_hash` repins in `contracts/stages/*.v0.json`,
   named in the grant); `.github/workflows/rust-ci.yml` comments
   **plus** the CI env-var names `SALSA_GITLEAKS_BIN` /
   `SALSA_CARGO_DENY_BIN` → `MAMBO_*` (deferred from SALSA-4-02;
   safe now because the dual-name readers have been live for the
   whole window); `.gitleaks.toml` header comment.
6. **Immutable history untouched:** historical reports, escalations,
   tickets, audit records, and the gap ledger's recorded rulings keep
   their SALSA text verbatim (plan ground rule 2 and the plan's
   inventory classification).

**Blast radius:** LOW technically (prose and comments; the only
functional bits are the CI env names, protected by the SALSA-4-02
fallback, and any repinned workflow hashes), HIGH procedurally
(amendment discipline, lock process). **Rollback:** single-commit
revert; no state, no data, no running-service behavior depends on
these files except the rust-ci env names, which the still-live
fallback covers in both directions.

## 3. Acceptance criteria

1. [ ] The single batched T3 grant enumerating every touched locked
   file is cited in the dispatch record and deliverable report; the
   diff touches no file outside the enumeration.
2. [ ] AGENTS.md is phase-agnostic per gap #39 (no phase-numbered
   instructions; instruction hierarchy stated; MAMBO-titled) and the
   instruction/contract consistency check exists and passes.
3. [ ] Every ADR and critique touched carries exactly one dated
   amendment note; a diff review proves no frozen body text changed.
4. [ ] CI is green with `MAMBO_GITLEAKS_BIN` / `MAMBO_CARGO_DENY_BIN`
   set in `.github/workflows/rust-ci.yml`; if `.agent/workflows/*`
   prose changed, `contracts/stages/*.v0.json` hashes verify against
   the edited files.
5. [ ] A tree-wide `rg -il salsa` after merge matches the plan's
   expectation: remaining hits are immutable history (tickets,
   reports, escalations, evidence-referenced records, pre-rename
   identifiers kept by design) — enumerated with justification in the
   deliverable report.
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Any locked-file edit outside the T3 grant's enumeration.
- Rewriting ADR/critique body text (amendment notes only), or any
  policy/tier/rule semantic change in `docs/policies/*`.
- Historical reports, tickets, escalations, audit records, the gap
  ledger's recorded rulings, `docs/tickets/**` contents or filenames.
- Stage marker strings (SALSA-4-07) and all functional renames owned
  by earlier tickets.
- Removing the `SALSA_*` env fallback (separate future ticket).

## 5. Permitted new dependencies

None.
