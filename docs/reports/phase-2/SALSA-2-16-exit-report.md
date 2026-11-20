# SALSA-2-16 exit report — scoped context snapshot: two-tier repo map (repomap.v2)

## Outcome

`generate_repomap` no longer extracts every symbol of every supported file
in the repository. The map artifact is now `repomap.v2`, a deterministic
two-tier JSON document:

- **Skeleton tier (repo-wide):** every walked file appears with `path`,
  `size_bytes`, and `language` when an extractor supports it — no symbol
  items. Whole-repo situational awareness stays O(file count).
- **Detail tier (scope-only):** full symbol extraction (the unchanged
  `RustExtractor`/`MarkdownExtractor` items) only for files whose
  repo-relative path equals, or is under a directory named by, one of the
  request's declared target paths — the same path semantics
  `generate_source_context` already applies, fed by the same `paths` the
  snapshot stage already receives (declared targets plus the baseline
  manifests/`.lockedfiles` register). No new configuration, no environment
  variables. Empty declared paths produce an empty detail tier (skeleton
  only), never repo-wide detail.
- `skipped_files` (binary/unreadable), `total_size_bytes`, the trailing
  newline, path sorting, byte-identical determinism, and the fail-closed
  `map-exceeds-context-budget` check are unchanged from v1. Source-context
  generation and `SOURCE_CONTEXT_LIMIT_BYTES` are untouched; the harness
  knob stays at 512 KiB as backstop headroom.

The version was bumped consistently: `context-snapshot` constants and
module docs, `orchestration` workflow artifact keys and `context_sources`
names, the five planning stage contracts (`context-snapshot`, `architect`,
`critique`, `revise`, `happy-gate` — `contracts/stages/` is not a locked
path), and an Amendment A3 note in `contracts/stages/README.md`. No
dual-version support: v0 evidence refers to v1 maps by digest and remains
resolvable from the CAS; new runs emit v2 only. `crates/` and
`contracts/stages/` are grep-clean of the old version string.
`contracts/schemas/*` and `contracts/tests/*` reference no repo map and
were not touched.

Enterprise gap-ledger row 24 records the scaling path (code-index service:
tree-sitter/SCIP symbol graphs or embedding retrieval) and the property any
replacement must preserve: what the planning model saw is a
digest-addressed, reproducible artifact on the evidence chain —
nondeterministic retrieval that cannot be replayed is not acceptable
without an equivalent evidence mechanism.

## Live planning smoke (AC 5)

`plan-ticket.sh run docs/tickets/phase-2/SALSA-2-17-budget-overshoot-exception.md
crates/orchestration/src crates/contracts/src`, pinned to the SALSA-2-16
implementation commit (`mario-guerra/salsa@33762d36be86c6ee17c42c009e812d1430f2e27b`),
request `01a1fae9-7b1b-7a1e-b1d0-57ceaf24f446`, evidence seq 39:

- context-snapshot verdict: **pass** (first attempt, no repairs).
- Full pipeline completed: architect → critique **GO** → happy-gate **GO**
  → tickets; model cost $0.48 of the $5.00 budget.
- **Map size before:** 283,139 bytes — the seq-34 unscoped v1 map that
  fail-closed against the 262,144-byte operator budget (seqs 34–35).
- **Map size after:** 45,223 bytes — the live `repomap.v2`
  (`sha256:591380f12a323973af56e1213fcda41c064bd6f3b42099576515aedc8aeae472`,
  verified in the CAS: `schema_version` is `repomap.v2`), an 84% reduction,
  landing far under both the original 262,144-byte budget and the 524,288
  backstop.

## Acceptance criteria

1. Ticket-sized scope ⇒ detail tier covers only declared paths and the map
   meets the 256 KiB budget v1 could not — unit-tested against a generated
   fixture (`ticket_scoped_map_meets_the_budget_that_unscoped_extraction_exceeds`:
   unscoped detail exceeds 262,144 bytes, scoped map passes under it).
2. Empty declared paths ⇒ skeleton-only map
   (`empty_declared_paths_produce_a_skeleton_only_map`).
3. Determinism: identical tree + identical scope ⇒ byte-identical map
   (`repeated_runs_are_byte_identical`, scope order permuted).
4. All five planning contracts reference `repomap.v2`; `rg 'repomap\.v1'
   crates contracts/stages` returns nothing.
5. Live planning smoke above: context-snapshot **pass** with the new map;
   before/after sizes recorded verbatim (283,139 → 45,223 bytes).
6. Gap-ledger row 24 added per N5.
7. DoD green from `crates/`: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` (all suites
   pass, 0 failures); `npm test` in `contracts/tests` (71 + 5 passed,
   0 failed).

Existing v1-shape tests were updated, not deleted: the golden fixture map
(regenerated as v2 with scope `docs` + `src`), path sorting, Git-metadata
exclusion, skipped files (binary supported file:
`binary_supported_files_stay_in_skipped_files`), truncation markers, and
the fail-closed budget test all survive the bump.
