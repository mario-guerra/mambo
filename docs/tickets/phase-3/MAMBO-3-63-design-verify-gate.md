# MAMBO-3-63 — Design verify: formal check of risk-triggered architecture specs

**Sprint:** 3 · **Priority:** P1 · **Effort:** L ·
**Status:** MERGED (`821000f`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** MAMBO-3-62 (named invariants are the properties the
design spec must check); MAMBO-3-54 (the pinned headless TLC runner
this ticket reuses).

**Spec basis:** ADR-0012 §Decision items 3–4 (architecture and
decomposition stages); operator direction (mario-guerra, 2026-12-08):
apply formal verification to user-defined specs so design
contradictions surface as counterexample traces at architecture time,
not as failed tickets downstream.

---

## 1. Why — a contradiction found at architecture time costs one revise loop

Today a self-contradictory or under-specified design is discovered
downstream: tickets fail review, builders escalate, humans re-argue the
spec — N tickets of churn for one design defect. The trust model that
fixed this for code (MAMBO-3-49: generation untrusted, checking
deterministic and trusted) applies unchanged one layer up: the
architecture stage's model may *write* a formal spec, but a
deterministic model checker decides whether the design honors the
PRD's named invariants, before decomposition spends a single token.

The design layer is language-agnostic: a TLA+ spec of a Python
service's protocol is exactly as checkable as one for Rust, so this
gate serves every future product the factory builds.

## 2. Required change

1. **Risk trigger, declared not inferred.** The architecture stage's
   output manifest gains a per-component formal-risk declaration:
   `formal: required` (stateful protocol, concurrency, multi-writer
   data, money/evidence integrity) or `formal: none` with a one-line
   justification. The declaration is part of the architecture artifact
   the critique stage already reviews; a missing declaration for any
   component is a fail-closed validation finding. (Deterministic
   checking of the *declaration's honesty* is critique/operator
   territory, as with TKT014 authorizations.)
2. **Spec artifacts.** For every `formal: required` component, the
   architecture stage must emit into the artifact store a TLA+ spec
   and TLC config whose checked properties name the PRD's `INV-` ids
   they verify (comment convention, mirroring the MAMBO-3-61
   provenance pattern). An `INV-` id that is behavioral for that
   component but appears in no spec property is a fail-closed finding.
3. **Design-verify step.** Between architecture acceptance and
   decomposition dispatch, a deterministic step runs the pinned TLC
   runner (MAMBO-3-54 toolchain, SHA-256-verified jar, headless) over
   every emitted spec: all properties must hold. PASS records the
   transcript digest as evidence on the program chain; FAIL feeds the
   counterexample trace into the architecture revise loop as stage
   input (the MAMBO-3-47 rejection-note threading is the precedent),
   bounded by the existing critique/revise loop budget, then
   escalates. No component triggering `formal: required` = the step
   records an explicit skip with the per-component justifications.
4. **Machine-half placement.** The step is deterministic machinery in
   the program workflow (no new LLM stage, no new model spend). If the
   frozen stage-name vocabulary or any frozen schema blocks wiring it,
   STOP and escalate the exact conflict — the Amendment-A4 / MAMBO-3-49
   precedent governs, and the escalation path is the operator.
5. **Operator surface.** `mambo program show` renders the design-verify
   status per component (checked / skipped-with-justification /
   failed), so Gate D ratification visibly includes the design
   evidence.

## 3. Acceptance criteria

1. [ ] Fixture program with a `formal: required` component and a spec
   whose properties all hold: design-verify PASSes, transcript digest
   is recorded on the program chain, decomposition proceeds (test).
2. [ ] Same fixture with a property violated: FAIL feeds the
   counterexample trace verbatim into the revise-loop stage input
   (test proving the trace reaches the model prompt and only there),
   and loop exhaustion escalates at a named gate (test).
3. [ ] A behavioral `INV-` id uncovered by any property of its
   component's spec is a fail-closed finding naming the id (test);
   a component missing the formal-risk declaration likewise (test).
4. [ ] An all-`formal: none` program records the explicit skip with
   justifications, runs no checker, and proceeds (test).
5. [ ] The checker invocation is the MAMBO-3-54 pinned runner; no new
   checker, no unpinned tool, nothing added to `cargo test`'s
   execution path (the design-verify tests script the checker's
   outputs through the existing fake-supervisor pattern, per the
   MAMBO-3-51 precedent for host tools).
6. [ ] `mambo program show` renders per-component design-verify status
   (test), machine output under new keys only.
7. [ ] Full DoD green.

## 4. Out of scope

- Verifying product *implementations* against the invariants — that is
  the per-language verify-profile series (Stateright for the factory
  itself per MAMBO-3-61; product-language analogs are future registry
  profiles).
- Formalizing every component: the trigger rule exists precisely so
  CRUD/UI components skip the formal layer by declared rule.
- Any new model-checking toolchain (tla-checker evaluation is
  MAMBO-3-60 and independent).
- LLM prompt engineering for spec quality beyond threading the
  counterexample trace into the revise loop.
- Edits to frozen schemas, ADRs, or `.lockedfiles` globs — conflicts
  STOP and escalate, never work around.

## 5. Permitted new dependencies

None in the Rust workspace. The model checker is the already-pinned
MAMBO-3-54 host toolchain.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green,
including the credentialed program-workflow tier if the ticket's tests
extend it (`-- --ignored` suites per `crates/README.md`).

## 7. Commit

Exactly one commit: `MAMBO-3-63: formal design-verify step between
architecture and decomposition`. No trailers.
