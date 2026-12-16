# Execution v2 — implementation tickets

**Authority:** ADR-0015 (operator T3 authorization + GO at Rev 6).
**Specification:** `docs/architecture/execution-v2-coherent-sessions.md`
(Rev 6) — authoritative; tickets cite its sections. If any ticket
discovers a locked edit the spec's locked-surface section does not
name, that ticket **escalates before work starts** (no locked file may
be touched; `.lockedfiles` applies).

**Standing rules for every ticket:** no new dependencies; exactly one
local commit per ticket, subject `MAMBO-V2-NN: <summary>`, **no
trailers of any kind**, never push; DoD = `cargo fmt --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace` all green from `crates/`, plus the ticket's
own validation.

## Dependency waves

| Wave | Tickets | Depends on |
|---|---|---|
| 1 | V2-01 (machine+resume), V2-04 (planner feature tickets), V2-07 (dashboard per-session view) | — |
| 2 | V2-02 (stage contracts + conformance), V2-05 (program dispatch) | 01; 01+04 |
| 3 | V2-03 (bar runner + continuity), V2-06 (merge-bars cell) | 01+02; 01+03 |

Wave members touch disjoint file sets by design; do not start a wave
until the prior wave's commits land.
