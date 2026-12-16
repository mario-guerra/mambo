# MAMBO-V2-02 — Stage contracts: review/fix v2 roles + conformance pins

**Wave:** 2 (after V2-01) · **Priority:** P1 · **Effort:** M
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§5.2 (review: pinned basis, one blocking round, verify-fix pass inputs),
§5.3 (test as bar runner), §11 (contracts item).
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-02: stage contracts v2 roles (review basis_ref, fix packaging, test bar-runner) + conformance`

## Scope — deliverable paths

- `contracts/stages/review.v0.json`
- `contracts/stages/fix.v0.json`
- `contracts/stages/test.v0.json` (role text only — `max_loops` was
  already moved to 3 by V2-01; do not change numeric limits)
- `crates/contracts/tests/stage_contracts.rs` (the conformance test
  pins the exact contract set and review wiring — it is expected to
  fail on first run and must be updated in the same commit)

**Frozen:** `contracts/schemas/*`, `contracts/tests/*`. A
`review-findings` artifact schema is explicitly **deferred to v2.1**
(ADR-0015 R3) — do not create one.

## Required changes

1. **`review.v0.json`:** prompt contract requires every blocking
   finding to carry a `basis_ref` citing a ratified intent, ticket
   requirement, frozen invariant, or probe-fidelity obligation
   (enforcement is procedural in v2.0 — the contract states the
   requirement; the verify-fix pass and merge sampling check it).
   A finding without a basis is non-blocking and auto-proposed as a
   bar clause. One blocking round: the verify-fix pass re-examines
   only the cited findings (closed set, no new blocking findings);
   keep the existing input set (`verify-report`, `prior-findings`,
   `fix-diff`) and `max_loops`/`cost_usd` as they are.
2. **`fix.v0.json`:** input packaging per spec §5 — the fix round
   receives the findings or failing-clause set that caused it plus its
   provenance (`review | verify | test`); state the
   provenance-conditioned re-entry (QA-provenance fixes return to
   verify then QA, not review).
3. **`test.v0.json`:** role text updated to the agentless bar-runner
   role (runs QA-class clauses deterministically; per-clause results
   recorded as attempt-scoped envelope measures; raw failures return
   to fix).
4. **`stage_contracts.rs`:** update pinned hashes/values so the suite
   is green and still pins the review wiring asserted by name in spec
   §5.2.

## Acceptance criteria

1. [ ] All three contracts updated as above; no schema files touched.
2. [ ] `cargo test -p contracts` green, including the updated
   conformance pins.
3. [ ] Full DoD green from `crates/`.
