# MAMBO-V2-06 — Restore `path-agreement` to T2 in merge bars

**Wave:** 3 (after V2-01, V2-03 — fidelity must have landed) ·
**Priority:** P2 · **Effort:** XS
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§5.4, §11 ("one cell").
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-06: restore path-agreement to T2 in merge bars`

## Scope — deliverable paths

- `config/merge-bars.v1.toml` — exactly one cell: the `path-agreement`
  bar returns to tier T2. Nothing else changes in the file.

## Acceptance criteria

1. [ ] One-cell diff; any config-validation test in the workspace
   still green.
2. [ ] Full DoD green from `crates/`.
