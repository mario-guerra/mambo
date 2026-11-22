# SALSA-2-18: Escalation outcome must carry the exhausting gate's own defects

**Sprint:** 2 · **Priority:** P1 · **Effort:** XS · **Status:** MERGED (907aabb)
**Dispatch mode:** direct build (defect fix — found in live operator validation 2026-11-22).

## 1. Defect

Live evidence: request `01a2058b-c20f-7b1d-9471-03d775b97b4b` (SALSA-2-06
planning run, evidence seq 47) exhausted happy-gate after 3 iterations.
Every happy-gate hold named a real defect, yet the terminal escalation
outcome recorded only the synthesized
`exhaustion-without-named-defects: happy-gate exhausted after 3 iterations`.

Root cause (`crates/orchestration/src/workflow.rs`, HappyGate arm of the
stage-completion match): on happy-gate exhaustion the code passes
`self.final_critique_defects.clone()` to `escalated(...)`. The happy gate
is reached only after critique verdicts **go**, so `final_critique_defects`
is empty at that point and the gate's own named defects — available in the
just-completed stage record (`result.record.defects`) — are discarded.
The synthesized entry (SALSA-2-12 N5) then masks them.

This degrades escalation disposition (SALSA-2-14): operators dispose
escalations from `outcome.escalation.defects`, which now lies about
defect-less exhaustion.

## 2. Required change

In the HappyGate exhaustion arm, pass the current stage record's defects
(the `defects` binding already in scope) instead of
`self.final_critique_defects.clone()`. The critique arm is already correct
(it assigns `final_critique_defects = defects` immediately before use) and
must not change behavior. The N5 synthesis rule is unchanged: it applies
only when the exhausting gate's final hold truly named no defects.

## 3. Acceptance criteria

1. Happy-gate exhaustion with named defects on the final hold produces an
   escalated outcome whose `escalation.defects` equals those named defects
   verbatim (unit test).
2. Happy-gate exhaustion with a defect-less final hold still synthesizes
   the canonical `exhaustion-without-named-defects:` entry (existing test
   stays green).
3. Critique exhaustion behavior is unchanged (existing tests stay green).
4. DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`; plus `npm test` in `contracts/tests`.

## 4. Out of scope

Any other workflow semantics; retroactive repair of the seq-47 record
(evidence is append-only; the stage records preserve the truth).

## 5. Permitted new dependencies

None.
