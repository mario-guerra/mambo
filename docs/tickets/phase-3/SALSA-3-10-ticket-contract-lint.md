# SALSA-3-10 — Normative ticket template and `salsa ticket lint`

**Sprint:** 3 / W1 · **Priority:** P0 · **Effort:** M · **Status:**
PROPOSED

**Depends on:** none. Touches `crates/salsa-cli`,
`docs/operations/` (new template documentation).

**Spec basis:** Phase-3 SCOPE §W1 — "ticket specification as a
contract": the ticket format is tribal knowledge encoded by example in
`docs/tickets/phase-2/` and prose in
`docs/operations/submitting-work.md`; W1 makes it normative and
deterministically checkable.

## 1. Why

Every pipeline run starts from a ticket, but nothing checks one. A
malformed ticket (missing acceptance criteria, no out-of-scope fence,
unknown status word) flows into planning and fails late, expensively,
or — worse — plans successfully against an under-specified contract.
The architect stage's discovery-first skill (SALSA-3-09) protects
against unverifiable *claims*; nothing yet protects against missing
*structure*. A deterministic lint is the cheap, fail-fast front gate,
and is the prerequisite for intake enforcement (SALSA-3-11) and any
non-CLI intake (W2), which must validate tickets it did not author.

## 2. Required change

1. **A normative ticket template** documented at
   `docs/operations/ticket-template.md`: required sections and their
   order (title header; Sprint/Priority/Effort/Status metadata line;
   Depends on; Spec basis; Why; Required change; Acceptance criteria;
   Out of scope; Permitted new dependencies), the closed status
   vocabulary (PROPOSED, PLANNED, PARKED, BLOCKED, BUILDING, MERGED,
   CUT), and the rules that are mechanically checkable: at least one
   checkbox-style acceptance criterion; a non-empty out-of-scope
   section; at most one amendment block; citation syntax for verified
   claims (`file:line` or anchored doc reference). The template must be
   derived from the *existing* phase-2/phase-3 ticket corpus — it
   codifies current practice, it does not invent a new format.
2. **`salsa ticket lint <path>...`**: a deterministic, offline
   subcommand (no DB, no network, no model) that validates one or more
   ticket files against the template. Exit 0 with no output on
   success; exit nonzero with one actionable error per violation
   (file, line, rule id, what to change). Rules are table-driven so
   SALSA-3-11 (intake) can call the same library function rather than
   shelling out.
3. **The existing corpus passes**: every non-CUT ticket under
   `docs/tickets/phase-3/` lints clean (phase-1/phase-2 tickets are
   historical artifacts and are out of scope). If codifying current
   practice surfaces a defect in an existing phase-3 ticket, fix the
   ticket to conform in the same commit and note it in the exit note.

## 3. Acceptance criteria

- [ ] `docs/operations/ticket-template.md` exists, is normative
      (MUST/MUST NOT language), and documents every rule the lint
      enforces — no unlisted rules, no unenforced MUSTs tagged as
      checked.
- [ ] `salsa ticket lint` validates files deterministically offline;
      same input, same output, no environment dependence.
- [ ] Violations produce actionable errors naming file, location,
      rule, and remedy; multiple violations are all reported in one
      run (no fail-at-first).
- [ ] All phase-3 tickets lint clean; the lint run over
      `docs/tickets/phase-3/*.md` is part of the ticket's test
      evidence.
- [ ] Lint logic lives in a library seam callable by intake
      (SALSA-3-11) without process spawning.
- [ ] Unit tests cover each rule's accept and reject cases.

## 4. Out of scope

- Intake enforcement (SALSA-3-11).
- Linting phase-1/phase-2 ticket corpora.
- Any model-assisted or semantic validation (claim truthfulness is
  SALSA-3-09's domain; this is structure only).
- CI wiring (locked path `.github/workflows/*`; needs a T3 exception
  — escalate if required rather than touching it).

## 5. Permitted new dependencies

None. Parsing must use the existing workspace dependency set.
