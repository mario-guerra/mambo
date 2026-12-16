# MAMBO-V2-05 — Program dispatch: feature sessions, seam checks, amend-edge, grant lanes

**Wave:** 2 (after V2-01, V2-04) · **Priority:** P1 · **Effort:** L
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§3, §6 (authority), §7 (budgets; standing auto-grant), §11; ADR-0015
R2 (standing auto-grant policy, ratified 2026-12-15).
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-05: program dispatch for feature sessions (seam checks, amend-edge, auto-grant lane)`

## Scope — deliverable paths

- `crates/orchestration/src/program_dispatch/**`
- `crates/orchestration/src/program.rs` /
  `crates/orchestration/src/execution/dispatch.rs` as needed (name
  what you touched)
- `config/operator-verbs.v1.toml` if the `amend-edge` verb registers
  there (unlocked)
- Associated tests

**Frozen:** `contracts/schemas/*`, `contracts/tests/*`, merge-engine
predicates. The merge engine itself is NOT redefined (ADR-0011
unamended).

## Required changes

1. **Feature sessions dispatch:** program dispatch consumes V2-04
   feature tickets; one session per feature ticket; session
   sub-envelope default $75, ratified with the ticket (spec §7).
2. **Seam checks at dispatch:** before dispatch, validate that
   declared seams are mutually consistent across the program's feature
   tickets (every consumed seam has a provider; path overlaps between
   features surface as a planning conflict, not a merge surprise —
   spec §3/§6, gap #114). Refusal is fail-closed with the conflict
   named.
3. **`amend-edge` operator verb:** the operator can amend a seam edge
   on a parked/escalated program without replanning from scratch
   (spec §6); recorded as an operator-verb evidence record like
   existing verbs.
4. **Engine-native grant lane (ADR-0015 R2):** within the
   program-ratified ceiling, the engine grants and records session
   sub-envelope raises without parking; **at the ceiling the session
   checkpoints and parks** with publication branch, continuity ledger,
   and per-clause state preserved on the park record. Grants are
   evidence records (follow the existing grant-record shape from the
   v1 grant lane if present).
5. **Merge-perform lane:** keep the engine-native merge-perform path
   working for feature sessions (per-session, not per-sub-ticket).

## Acceptance criteria

1. [ ] Dispatch refuses a ticket set with an unprovided consumed seam
   and names it; accepts a consistent set — both tested.
2. [ ] Auto-grant inside ceiling: raise recorded, no park; at ceiling:
   park record carries branch + ledger + per-clause state — tested.
3. [ ] `amend-edge` verb round-trips as an evidence record — tested.
4. [ ] Full DoD green from `crates/`.
