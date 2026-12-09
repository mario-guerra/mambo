# MAMBO-3-48 — Program layer: Gate D publication — crash-safe ratified-ticket publication

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** S ·
**Status:** MERGED (`0879f88`) — third of the Gate D split (parent SALSA-3-36
was CUT after the code-stage builder escalated it Substantive as an
XL single-commit member, evidence seq 445).

**Depends on:** MAMBO-3-47 (ratification + program-authority record —
publication is triggered by, and evidence-linked to, the consumed
Gate D approval).

**Spec basis:** ADR-0012 §Decision item 5 (publication); ADR-0010
(local publication path); SALSA-3-36 §0 intake clarifications
(operator/mario-guerra, 2026-12-08), which carry over verbatim.

---

## 1. Why — ratified work must exist where the factory reads tickets

Dispatch (SALSA-3-37) and every human surface read tickets from
`docs/tickets/`; a DAG ratified only inside the evidence store is
invisible to both. Publication closes the loop: the exact ratified
bytes land in the repository, factory-authored and evidence-linked,
so dispatch operates on files whose digests provably match what the
operator approved.

## 2. Required change

1. **Publication on ratification.** After the Gate D approval is
   consumed (MAMBO-3-47), ticket files are published from the
   ratified artifact tree into `docs/tickets/<program-id>/` via the
   existing local publication path (ADR-0010 conventions), committed
   with factory authorship, evidence-linked to the program chain.
2. **Digest equality.** The published bytes MUST equal the ratified
   artifact bytes — a digest check at publish refuses fail-closed on
   any mismatch.
3. **Crash safety.** Publication is idempotent and resumable: a crash
   after a partial publish converges on replay to the identical
   factory-authored commit, never a duplicate or divergent one
   (closure-derivation discipline — derive what remains from durable
   state, mirror of the SALSA-3-24 precedent).

## 3. Acceptance criteria

1. [ ] Live-shaped integration test: the SALSA-3-35 fixture program,
   ratified through the MAMBO-3-46/47 path, has its tickets appear
   under `docs/tickets/<program-id>/` in a factory-authored commit in
   a temporary local publish repository (resolved through
   `MAMBO_LOCAL_PUBLISH_REPO` per SALSA-3-36 §0.2) whose file digests
   match the ratified artifact (asserted by the test; no live
   database dependency).
2. [ ] A mutated artifact byte between ratification and publish is
   refused by the digest check, fail closed (test).
3. [ ] Replay/crash convergence: re-driving publication after a
   simulated partial publish yields the identical commit, not a
   duplicate (test).
4. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Dispatch of published tickets (SALSA-3-37); rollup (SALSA-3-38).
- Any remote publication target (ADR-0010 local path only).
- Delta-ratification of revised DAGs mid-program.

## 5. Permitted new dependencies

None. Publication, evidence, and digest machinery all exist.
