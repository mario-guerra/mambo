# MAMBO-5-01 — Bake the product-ticket pre-flight into the ticket-authoring skills

**Sprint:** 5 · **Priority:** P2 · **Effort:** S · **Status:**
MERGED (`0776c99`) (dispatch gated: per the phase-5 README, nothing in this
phase dispatches while program 10 has a run in flight; **additionally
gated on one T3 operator approval enumerating every locked file named
below**)

**Depends on:** nothing in-phase. Touches, under the T3 grant only:
`.agent/workflows/draft-ticket.md`, `.agent/workflows/product.md`,
`.agent/workflows/tickets.md`. Unlocked collateral it must stay
consistent with: `docs/operations/ticket-template.md` ("Product-ticket
pre-flight" subsection, already merged) and
`docs/reports/program-10/ticket-authoring-learnings.md`.

**Spec basis:** `docs/reports/program-10/ticket-authoring-learnings.md`
(the eight-rule pre-flight distilled from seven escalation cycles,
five of them authoring gaps); the operator's standing directive
(2026-12-03): "All of this will need to be documented and added to
the skill, an end user should not hit this friction if we can avoid
it"; `.lockedfiles` and the T3 approval process.

## 1. Why

MAMBO-10-02 took eight submissions to clear planning. Five of the
seven escalation cycles had one root shape: the ticket implied a
behavior without pinning it, and a gate correctly refused to let a
model invent the decision. Each cycle cost a replan (~$1–1.50) and an
operator round-trip. The remediation is already written and merged as
unenforced guidance in `docs/operations/ticket-template.md`; this
ticket moves it into the skills that actually drive ticket authoring,
so the pre-flight runs where drafts are produced instead of relying
on an author happening to read the template guidance.

## 2. Required change

1. **T3 GATE (operator action, not builder work):** before dispatch,
   the operator grants a T3 approval enumerating the three locked
   workflow files above. Without the recorded grant the ticket must
   not dispatch; with it, no file outside the enumeration is touched.
2. **`draft-ticket.md`:** add a mandatory "Product-ticket pre-flight"
   step, executed before a draft is presented to the operator, with
   the eight rules exactly as distilled (source of truth:
   `docs/reports/program-10/ticket-authoring-learnings.md` §2):
   external facts verified and dated; every acceptance criterion
   reachable under the pinned configuration; failure polarity written
   (fail-open vs fail-closed) for every accounting or validation
   path; recovery state machines complete (every transient failure
   has a pinned recovery or a pinned abort); any concurrency or
   dedup behavior names its authorized mechanism; acceptance
   authority named for every criterion that cannot be verified by
   committed offline evidence; design language bound when the
   deliverable has a UI; models and budget pinned, never left to the
   pipeline to guess.
3. **`product.md`:** reference the same pre-flight at the point where
   product intent is turned into ticket scope, so product-shaping
   conversations surface the eight questions before drafting starts.
4. **`tickets.md`:** cross-reference the pre-flight and the template
   subsection so all three skills name one canonical rule list; the
   rules themselves live in one place (the learnings report), the
   skills instruct and link rather than fork the text.
5. **Hash repins:** if any edited workflow is pinned by a stage
   contract, update the consequent `skill_ref.content_hash` values in
   `contracts/stages/*.v0.json` in the same commit, and name every
   repinned contract in the deliverable report. If none are pinned,
   the report states that explicitly.

**Blast radius:** LOW technically (instructional prose plus any
consequent hash repins), HIGH procedurally (locked files, T3 grant).
**Rollback:** single-commit revert.

## 3. Acceptance criteria

1. [ ] The T3 grant enumerating the three locked files is cited in
   the dispatch record and deliverable report; the diff touches no
   locked file outside the enumeration.
2. [ ] `draft-ticket.md` contains the mandatory pre-flight step with
   all eight rules, consistent with (and linking to) the learnings
   report and the template subsection; `product.md` and `tickets.md`
   reference it without forking the rule text.
3. [ ] Any stage contract pinning an edited workflow verifies against
   the edited file (`skill_ref.content_hash` repins committed
   together), or the deliverable report states none are pinned.
4. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Any change to gate behavior, stage contracts beyond hash repins, or
  policy/tier semantics.
- Editing the rule content itself (the learnings report is the source
  of truth; disagreements with a rule go back to the operator, not
  into this diff).
- `docs/operations/ticket-template.md` (already merged) and any other
  locked file not in the enumeration.

## 5. Permitted new dependencies

None.
