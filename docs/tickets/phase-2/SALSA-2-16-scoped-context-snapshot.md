# SALSA-2-16 — Scoped context snapshot: two-tier repo map (repomap.v2)

**Sprint:** 2 · **Priority:** P1 · **Effort:** M · **Status:** READY (direct dispatch)

**Depends on:** nothing unmerged (touches `crates/context-snapshot`,
`contracts/stages/*` planning contracts, orchestration constants, harness).

**Spec basis:** reference architecture context-governance principle (each
stage receives only the context its contract declares); the live failure at
evidence seqs 34–35 (map fail-closed at 283,139 bytes against the 262,144
operator budget after the sprint-2 merges).

## Problem

`generate_repomap` extracts **every symbol of every supported file in the
repository**, so the map artifact grows O(repo symbols) and will keep
crossing any fixed budget as the factory builds itself (it already did:
seqs 34–35 were abandoned runs, $0 spent, designed fail-closed). The
operator knob was raised 256 KiB → 512 KiB as a stopgap
(`plan-ticket.sh`), but the growth is structural, and an unscoped map also
hands every planning stage far more context than its request declares —
cost without relevance.

The map must scale with the **request's declared scope**, not the repo.

## Normative requirements

**N1 — Two-tier map format, `repomap.v2`.** One deterministic JSON
artifact (path-sorted, trailing newline, byte-identical across runs for
identical trees — same determinism discipline as v1) with two tiers:
- **Skeleton tier (repo-wide):** every walked file appears with `path`,
  `size_bytes`, and `language` (when a extractor supports it) — **no
  symbol items**. This preserves the architect's whole-repo situational
  awareness at O(file count).
- **Detail tier (scope-only):** full symbol extraction (current
  `RustExtractor` / `MarkdownExtractor` items) **only** for files under
  the request's declared target paths. A file is in-scope iff its
  repo-relative path equals, or is under a directory named by, one of the
  declared paths (same path semantics `generate_source_context` already
  applies).
- `skipped_files` (binary/unreadable) behavior unchanged. The
  `schema_version` field value is `repomap.v2`; `total_size_bytes` and
  the fail-closed budget check are retained unchanged.

**N2 — Scope comes from the request, not new configuration.** The declared
paths already flow into the snapshot stage (the same `paths` used by
`generate_source_context`); `generate_repomap` gains that parameter. No
new config file, no environment variables. Empty declared paths = empty
detail tier (skeleton only), not repo-wide detail — fail toward less
context, never more.

**N3 — Version bump, consistently.** `repomap.v1` → `repomap.v2`
everywhere it is named: `crates/context-snapshot` constants,
`crates/orchestration` workflow artifact keys and contract-shape
assertions, and the five planning stage contracts that name it
(`context-snapshot`, `architect`, `critique`, `revise`, `happy-gate` —
`contracts/stages/*` is **not** a locked path; `contracts/schemas/*` and
`contracts/tests/*` do not reference the map and must not be touched). No
dual-version support: v0 planning evidence already on the chain refers to
v1 maps by digest and remains resolvable from the CAS; new runs emit v2
only.

**N4 — Budget semantics unchanged.** The map still fail-closes against
`context_budget_bytes`; the source-context artifact still truncates at
`min(budget, SOURCE_CONTEXT_LIMIT_BYTES)`. The harness knob stays at
512 KiB as backstop headroom — with N1 the map should land far under it
for ticket-scoped requests.

**N5 — Enterprise gap-ledger row.** Add one row: at enterprise/monorepo
scale, structural scoping gives way to a real code-index service
(tree-sitter/SCIP symbol graphs or embedding retrieval). Any such
replacement must preserve the property this design relies on: **what the
planning model saw is a digest-addressed, reproducible artifact on the
evidence chain** — nondeterministic retrieval that cannot be replayed is
not an acceptable scaling path without an equivalent evidence mechanism.

**N6 — Tests.**
- Unit: a fixture tree proving in-scope files carry items while
  out-of-scope files appear skeleton-only with correct `size_bytes`/
  `language`; empty-scope ⇒ skeleton-only; determinism (two runs,
  identical bytes); budget fail-closed still enforced; `schema_version`
  is `repomap.v2`.
- Existing v1-shape tests updated, not deleted — coverage of path
  sorting, skipped files, and truncation markers must survive the bump.
- Contract tests keep passing with the five updated `artifact_ref`
  strings.

## Acceptance criteria

1. A snapshot of this repository with a ticket-sized declared scope (e.g.
   one crate + `contracts/stages`) produces a `repomap.v2` whose detail
   tier covers only the declared paths, and whose total size is under the
   256 KiB that v1 could no longer meet (asserted in a test against a
   fixture, not against the live repo).
2. Empty declared paths produce a skeleton-only map (unit-tested).
3. Determinism: identical tree + identical scope ⇒ byte-identical map
   (unit-tested).
4. All five planning stage contracts reference `repomap.v2`; no reference
   to `repomap.v1` remains anywhere outside historical evidence/docs
   (grep-clean in `crates/`, `contracts/stages/`).
5. A live planning smoke (`plan-ticket.sh` against a real ticket) runs
   context-snapshot to a **pass** verdict with the new map; the exit
   report records the map's byte size before/after (seq-34 baseline:
   283,139 unscoped).
6. Gap-ledger row per N5.
7. Standard DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`; plus `npm test` in `contracts/tests`.

## Out of scope (forbidden)

- Embedding/vector retrieval, language-server or tree-sitter indexing,
  cross-file dependency closure ("include what scope imports") — ledger
  path, not now.
- Any change to `contracts/schemas/*`, `contracts/tests/*`, or other
  locked paths.
- Changing source-context generation, `SOURCE_CONTEXT_LIMIT_BYTES`, or
  budget plumbing beyond passing the already-available paths parameter.
- New extractors or symbol-extraction changes for existing languages.

## Permitted new dependencies

None. (`ignore`, `serde_json`, `sha2`, `tempfile` are already in-tree.)

## Validation

Standard DoD (AC 7) from `crates/`, plus the live planning smoke (AC 5)
with verbatim before/after map sizes in the exit report.

## Verified premises (re-verify before relying; do not trust line numbers)

- `crates/context-snapshot/src/lib.rs`: `SCHEMA_VERSION = "repomap.v1"`;
  `generate_repomap(checkout, context_budget_bytes)` walks everything via
  `ignore::WalkBuilder` (`.hidden(false)`, `.git` filtered) and extracts
  items for every supported file; `generate_source_context` already takes
  declared `paths`; map fail-closes, source truncates at
  `min(budget, SOURCE_CONTEXT_LIMIT_BYTES)`.
- `crates/orchestration/src/workflow.rs`: snapshot stage asserts contract
  `expected_outputs == ["repomap.v1", "source-context.v1"]`, stores both
  to CAS, keys artifacts map by `"repomap.v1"`.
- `contracts/stages/{context-snapshot,architect,critique,revise,happy-gate}.v0.json`
  name `repomap.v1`; `contracts/stages/*` is not in `.lockedfiles`.
- No file under `contracts/schemas/`, `contracts/tests/`,
  `docs/policies/`, or `.agent/workflows/` mentions `repomap`
  (grep-verified at 75192b3).
- `crates/orchestration/scripts/plan-ticket.sh` submits
  `context_budget_bytes: 524_288` (raised from 262_144 after seqs 34–35).
