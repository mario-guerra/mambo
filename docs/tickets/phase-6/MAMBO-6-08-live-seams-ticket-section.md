# MAMBO-6-08 — Live-seams section in the normative ticket template

**Sprint:** 6 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`5873395`)

**Depends on:** none. Touches `docs/operations/ticket-template.md`
(NOT a locked glob), `crates/contracts/src/ticket_lint.rs`,
`crates/orchestration/src/workflow.rs` (the tickets-stage grammar
instruction), and test fixtures. No locked files, no schema changes.

**Spec basis:** `docs/enterprise-gap-ledger.md` gap #98, remedy 3:
the ticket template gains a "live seams" section enumerating every
stubbed boundary and the scripted live check that covers it; the exit
report must cite each check's result.

## 1. Why

MAMBO-10-01 landed with 200+ offline tests green and then died eight
times in its first eight live sessions, every failure at a seam the
offline suite stubbed by design. Offline gates verify a product
agrees with itself, not with the world — and stub fidelity is bounded
by the same model knowledge that wrote the code, so the stub and the
bug share an author. The factory's enforcement point for "what done
means" is the normative ticket template and its mechanical lint;
live-seam contact belongs there.

## 2. Required change

1. **Template section.** `docs/operations/ticket-template.md` gains a
   `## Live seams` section in the canonical skeleton and a new
   normative rule (next free id, expected **TKT012**): the section
   MUST enumerate every boundary the ticket's offline tests stub
   (external APIs, realtime channels, auth/keys, production-build
   behavior) each paired with the scripted live check that covers it —
   or state `None.` followed by a one-sentence justification when the
   ticket genuinely has no stubbed external seam (most factory-internal
   tickets). Section 3 (non-normative guidance) documents the exit
   report expectation: cite each live check's result before claiming
   landed, with the gap #98 defect family as the cautionary example.
2. **Lint rule.** `ticket_lint.rs` enforces TKT012: section present,
   in the TKT006/TKT007 ordering scheme, non-empty, and if the content
   is `None.` it must carry the justification sentence. The rule's
   diagnostics follow the existing Violation shape (stable rule id,
   location, message, remedy in template terminology).
3. **Backward compatibility is a hard constraint.** The phase-3
   corpus conformance test (`salsa-cli/tests/ticket_lint_cli.rs`,
   which lints `docs/tickets/phase-3/` wholesale) MUST stay green
   without rewriting historical tickets — they are immutable recorded
   history. Choose and document a deterministic applicability
   condition (e.g. the rule fires only for tickets whose numeric
   phase in the TKT001 title is above a stated cutoff); the condition,
   its rationale, and the cutoff MUST be stated in the template rule
   text itself so the lint still enforces no rule the template does
   not state.
4. **Generated tickets comply.** The tickets-stage grammar
   instruction (`tickets_grammar_instruction` in
   `crates/orchestration/src/workflow.rs` — code, not a locked
   workflow file) instructs planning-generated tickets to include the
   Live seams section with per-seam scripted checks, so
   future product tickets arrive conformant rather than being
   lint-rejected at intake.

## 3. Acceptance criteria

- [ ] Template documents TKT012 with the MUST sentences above,
      including the applicability condition; the lint enforces
      exactly those sentences (unit tests: missing section, empty
      section, bare `None.` without justification, conformant seam
      list, conformant justified `None.`).
- [ ] Historical corpus test stays green with zero edits to
      `docs/tickets/phase-3/` (and no edits to any phase-1 ticket,
      which are locked).
- [ ] A new-phase fixture ticket without the section is rejected with
      the TKT012 diagnostic through the real `mambo ticket lint` CLI
      path (CLI-level test, existing test patterns).
- [ ] Intake refuses a submission whose ticket violates TKT012 with
      the existing `ticket_lint` violation payload shape (intake test).
- [ ] The grammar instruction names the section and the per-seam
      check requirement; the existing grammar-validation path still
      accepts a conformant generated ticket (unit test over the
      instruction + validator).
- [ ] No locked files, no schema changes, no new dependencies.

## 4. Out of scope

- Gap #98 remedies 1, 2, and 4 (live probes, round-trip tests,
  production-build demos) — standing practice in product repos, not
  factory code.
- Any automated execution of the live checks by the factory (the
  section is a contract for humans and exit reports, not a runner).
- Gap #99 provenance tagging (MAMBO-6-09, sequenced after this).
- Edits to `.agent/workflows/*` (locked; the grammar instruction in
  code is the permitted seam).

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` (includes the
lint unit tests, the corpus test, and the CLI tests), plus the intake
Postgres-gated suite under the `SALSA_TEST_*_DATABASE_URL` convention.

## 7. Escalation path

If the applicability condition cannot be made deterministic without
touching locked or frozen surfaces, or the corpus cannot stay green
without edits: STOP and record the exact conflict in the lane report.
