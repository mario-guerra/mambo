# SALSA-3-40 — Output contracts into stage inputs; early declaration validation

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** S ·
**Status:** MERGED (merge `1787cdd`) — closes the out-of-band-merge residue, half 2. Proven in production 2026-12-04: execution d319d597 (MAMBO-10-02-01) produced a correct `.salsa/deletion-declarations.toml` for its `style.css` deletion and published cleanly.

**Depends on:** nothing unmerged — the guard (SALSA-3-05) and stage
input assembly exist.

**Spec basis:** gap ledger row #52; SALSA-3-28 publish refusal
2026-12-02 ("guard declaration mismatch" on the first legitimate
test-path edit, operator merge `1475d33`); `crates/gh/src/admission.rs`
(the declaration guard); gap #39 (instruction/contract reconciliation).

## 1. Why — a contract agents never see converts first use into an outage

Publish admission requires every modified or deleted test-path file to
be declared in `.salsa/deletion-declarations.toml` INSIDE the result
tree — but that requirement appears in no stage input and no ticket
template; it lives only in the guard's source. The first candidate to
legitimately touch `tests/` files (SALSA-3-28) was refused at publish
for omitting a file nobody told it to produce, after acceptance, when
the claim-locked tree was immutable — forcing an operator out-of-band
merge. The cost of discovering an output contract rises an order of
magnitude at each later gate; this one was discovered at the last.

## 2. Required change

1. **Contract into stage inputs.** The code and fix stage inputs gain
   a declarations-contract section (assembled by the stage-input
   builder from the guard's own rule constants, not hand-duplicated
   prose): if the diff modifies or deletes any policed test-path file,
   the result tree MUST contain `.salsa/deletion-declarations.toml`
   declaring each such path, with the exact format the guard parses.
2. **Early validation at the test stage.** Before the deterministic
   test command runs, the test stage validates the workspace diff
   against the declarations file using THE SAME parsing/matching code
   the publish guard uses (shared function, not a reimplementation). A
   mismatch fails the stage with the guard's exact refusal text —
   cheap, pre-acceptance, while the candidate can still be fixed.
3. **Single source of truth.** The policed path classes and
   declaration format stay defined in one module consumed by both the
   publish guard and the test-stage pre-check, so the two can never
   drift (the gap #46 lesson applied to this guard).

## 3. Acceptance criteria

1. [ ] Stage-input snapshot test: a diff touching `tests/` produces a
   code-stage input containing the declarations contract; a diff not
   touching policed paths omits it.
2. [ ] Test-stage pre-check: workspace fixtures for (a) undeclared
   test-path modification → stage fails with the guard's refusal text
   before the test command runs; (b) correct declaration → proceeds;
   (c) no policed changes, no declarations file → proceeds (tests).
3. [ ] Shared-rule proof: a unit test asserts the pre-check and the
   publish guard accept/refuse identical fixture sets (same function,
   table-driven).
4. [ ] The SALSA-3-28 scenario replayed as a fixture now fails at the
   test stage with an actionable message, not at publish (test).
5. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Changing what the guard polices or the declaration format itself.
- The broader AGENTS.md/instruction reconciliation (gap #39) beyond
  this one contract.
- Review-stage awareness of declarations (review judges the patch;
  the deterministic stages own the contract).

## 5. Permitted new dependencies

None. The guard code is in-repo; the pre-check reuses it.
