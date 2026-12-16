# MAMBO-V2-01 — State machine + resume lane: v2 core delta

**Wave:** 1 · **Priority:** P0 (critical path) · **Effort:** L
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§4 (re-check failure path), §5 (state-machine delta + diagram), §5.0,
§5.3 (verify-receipt conjunct grammar), §7 (loop budgets), §9 (measure
channel), §11 (machine ticket, both parser requirements).
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-01: machine+resume v2 core (provenance routing, re-check phase, patch-digest grammar)`

## Scope — deliverable paths

- `crates/orchestration/src/execution/machine.rs`
- `crates/orchestration/src/execution/resume.rs`
- `contracts/stages/test.v0.json` (one key: `max_loops: 2 → 3`)
- Tests in the same crate(s); machine/resume **parity tests are
  mandatory** (spec §11).

Touch nothing else. `contracts/schemas/*`, `contracts/tests/*`, and the
merge engine are frozen — v2 fits them as-is; if you believe otherwise,
STOP and escalate in your run report.

## Required changes

1. **Fix provenance.** The machine records why each fix round was
   entered: `review | verify | test`. Carried through fix completion;
   recorded as envelope measure `fix.provenance=<value>` **at
   escalation** (spec §5). `FixResumePriors` (machine.rs ~:128-141)
   currently has 8 counter fields and no provenance — extend it, and
   `resume.rs` must read the measure back **fail-closed**: a resumed
   terminal with no readable provenance measure escalates rather than
   guessing a route.
2. **Provenance-conditioned post-verify routing.** Today verify-pass
   routes unconditionally to Review (machine.rs ~:505-509). Under v2,
   a fix round whose provenance is `test` (QA findings) routes
   fix → verify → **Test (QA)**, never through Review. Review-provenance
   and verify-provenance fixes keep today's route. The verify-failure
   loop (consecutive counter, resets on pass) is unchanged.
3. **Probe-fidelity re-check phase.** A new machine phase, ≤ 1 re-check
   per QA round, with its own counter. The re-check is recorded as a
   **discriminated `review` stage record**: envelope measure
   `review.dispatch-class:attempt-<N>=probe-fidelity-recheck`. Both the
   machine's `review_holds` counter (~:546-549, cumulative, terminal
   at 3) and resume's reconstruction (resume.rs ~:689, which today
   counts ALL Hold-verdict review records) must **exclude** records
   carrying the discriminator. Failure path per spec §4: infidelity
   rejects the amendment, the finding returns to the authoring fix
   round, second strike escalates as a bar defect. Verdict + findings
   digest recorded as `bar.probe-fidelity-recheck` envelope measures.
4. **Verify detail grammar, additive.** The verify check detail
   (machine.rs ~:925-945) gains `,patch=<digest>` after the existing
   `verify-report.v1=<digest>` field. Both parser requirements from
   spec §11 are mandatory: (a) split the detail on the **first** `,`
   and validate digest shape, refusing (fail-closed) on malformed —
   the shipped `strip_prefix` reader (resume.rs ~:734-739) returns the
   entire remainder and would fail open; (b) **accept the pre-v2
   single-field form**, because parked terminals from before this
   change resume after it.
5. **`test.v0.json` `max_loops: 2 → 3`** — production reads this into
   `LoopLimits` (wiring.rs ~:167-183); confirm the machine honors 3 QA
   rounds and that `crates/contracts/tests/stage_contracts.rs` still
   passes (if it pins the old value, update the pinned value in this
   commit and say so in the report).
6. **Measures discipline (spec §9).** Every new measure goes to
   `outcome.measures` (flat strings, stage-and-attempt key prefixes).
   Stage records are closed objects — do NOT add fields to them.

## Acceptance criteria

1. [ ] QA-provenance fix rounds route fix→verify→QA; review- and
   verify-provenance fixes keep the current route — covered by machine
   transition tests.
2. [ ] Re-check records do not increment `review_holds` in machine OR
   resume; a parity test proves both implementations agree on a
   synthetic envelope containing discriminated and plain review
   records.
3. [ ] Detail parser: new-form round-trips; malformed digest refuses
   (fail-closed); pre-v2 single-field form parses — all three as
   tests.
4. [ ] Provenance resume is fail-closed (test: missing measure ⇒
   escalation, not a guessed route).
5. [ ] Full DoD green from `crates/`.
