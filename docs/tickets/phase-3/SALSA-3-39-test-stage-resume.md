# SALSA-3-39 — Test-stage resume for HumanVerdict accepts of pre-test escalations

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** M ·
**Status:** MERGED (`d2ff74d`, merge `b78bbdb`) — closes the out-of-band-merge residue, half 1.

**Depends on:** SALSA-3-24 (plan execution closure — MERGED); the
escalation disposition machinery (`salsa escalation resolve`).

**Spec basis:** gap ledger row #51; SALSA-3-27 take 17 (first
HumanVerdict accept, publish refused, operator cherry-pick `67bee9b`,
2026-12-02); `orchestration/src/execution/engine.rs::completion_claims`
(result-tree claim minted only by a passing test stage); field guide
§10 (override re-entry).

## 1. Why — human override of one gate must not void the gates below it

A HumanVerdict accept of a review-stage escalation produces an
accepted-but-unpublishable candidate: the `request:result-tree:v1`
claim is minted only by a PASSING test stage, and a request that
escalated at review never ran its test stage. `salsa publish` then
fail-closed refuses — correctly — and the only road to main is an
operator out-of-band cherry-pick that breaks the evidence chain
exactly where provenance matters most. The operator's verdict replaced
the REVIEW gate; nothing entitles it to silently replace the TEST
gate, and nothing should force it to bypass publish admission.

## 2. Required change

1. **Resume path.** When `salsa escalation resolve --decision accept`
   resolves an escalation raised BEFORE the test stage ran, the
   execution workflow resumes at the deterministic test stage ONLY:
   the accepted candidate's workspace state (the escalated stage's
   recorded bundle) is checked out and the test stage runs under the
   normal engine — same sandbox, same pinned image, same deterministic
   command — minting the result-tree claim on pass. No generator or
   review stage re-runs; the human verdict stands as the review
   verdict, recorded as such.
2. **Fail path.** A failing resumed test stage escalates normally
   (fresh escalation, test gate); it does not loop.
3. **Evidence.** The resume is narrated on the request chain
   (`resume-basis: HumanVerdict <disposition digest>`), so a published
   tree traces: escalation → accept disposition → resumed test pass →
   result-tree claim → publish. `salsa runs show` renders the resumed
   stage like any other.
4. **Publish admission unchanged.** `publish` keeps requiring the
   result-tree claim; this ticket makes the claim earnable, not
   optional. Post-test accepts (claim already present) are unaffected;
   accepts of non-resumable terminals (killed/rejected) remain
   refusals.

## 3. Acceptance criteria

1. [ ] Workflow test: a request escalated at review, accepted via
   `escalation resolve`, resumes the test stage, mints the result-tree
   claim on pass, and `publish` admits it through the standard path —
   no out-of-band step.
2. [ ] Workflow test: the resumed test stage FAILS → new escalation at
   the test gate; no claim minted; publish still refuses.
3. [ ] Accept of a post-test escalation does not re-run the test stage
   (regression); accept of a killed request still fails closed (test).
4. [ ] Evidence chain for a resumed request verifies (`salsa verify`)
   and shows the resume-basis narration ordered between disposition
   and test records (test).
5. [ ] Live validation: re-run the SALSA-3-27 take-17 scenario shape
   on a sample request end-to-end (escalate at review via fixture,
   accept, resume, publish to the local target) — documented in the
   ticket exit note.
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Resume semantics for any gate other than the deterministic test
  stage (no review re-entry, no partial generator resume).
- Changes to disposition semantics, closure derivation, or publish
  admission rules.
- Retroactive repair of historical out-of-band merges (gaps #51/#52
  record them; they stand).

## 5. Permitted new dependencies

None. Engine, sandbox, escalation, and publish machinery all exist.
