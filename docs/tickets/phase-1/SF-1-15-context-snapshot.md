# SF-1-15: `context-snapshot` stage — tree-sitter symbol map

**Sprint:** 4 · **Priority:** P0 · **Effort:** M · **Status:** DEFERRED UNTIL SF-1-14

## 1. Overview

The deterministic stage that turns a pinned repo into a token-efficient
orientation artifact: a structural symbol map (files, symbols, signatures,
line ranges) instead of file dumps — ADR-0008's ~93% input-reduction
technique, and the first real stage the runner executes.

## 2. Technical

Spec: ADR-0008 §3 (structural repo maps; known failure mode: module-level
items missed by function-only indexing — index top-level items explicitly);
stage-contract schema (deterministic stage: no model invocations, no
repairs); evidence schema stage record.

- Implemented as a deterministic stage binary/function registered with the
  stage runner: input = `repo@sha` checkout (from `target_refs`); output =
  one content-addressed JSON artifact.
- **Symbol map format** (documented in the crate, versioned `repomap.v1`):
  per file — path, language, top-level items (functions, methods, types,
  consts, module-level statements) with name, kind, signature line,
  `start_line..end_line`. Rust and Markdown extractors in P1 (the factory
  plans itself; its repo is Rust + Markdown); extractor interface takes a
  language grammar so Phase 2 can add more without redesign.
- Tree-sitter grammars pinned; files with no grammar listed by path +
  size only (never silently omitted — the map must account for every
  tracked file or name what it skipped).
- Deterministic by construction: stable ordering (path-sorted, line-
  sorted), no timestamps inside the artifact; same input tree ⇒
  byte-identical artifact (hash test).
- Size guard: map total size reported; if the map alone exceeds the
  stage-contract input budget for downstream stages, the stage fails
  Substantive with a named defect (`map-exceeds-context-budget`) rather
  than silently truncating.

## 3. Validation

- Fixture repo with known symbols (functions, impl blocks, consts,
  module-level `static`s — the ADR's named failure mode) → golden-file
  map; determinism test (two runs, identical bytes); unknown-language
  file accounted for; evidence record for the stage validates as
  deterministic (no invocations, `format_repairs: 0`).

## 4. Acceptance criteria

- [ ] Golden-file test covers module-level items explicitly.
- [ ] Byte-deterministic across runs; artifact content-addressed.
- [ ] Every tracked file accounted for in the map or its skip list.
- [ ] Runs end-to-end under the stage runner against this repo itself,
      producing a schema-valid stage record.

## 5. Dependencies

- Blocked by: SF-1-14. Blocks: SF-1-17 (planning stages consume the map).

## 6. Cross-boundary impact

The `repomap.v1` artifact format is consumed by every probabilistic
planning stage's prompts (SF-1-16 contracts name it as an input) — version
it from day one; changes bump the version string.

## 7. Permitted new dependencies

`tree-sitter`, `tree-sitter-rust`, `tree-sitter-md` (pinned), `ignore`
(gitignore-aware walk).

## 8. Out of scope

Targeted line-range *fetch* service (prompt-side; SF-1-17 assembles
line-range excerpts from the map using plain file reads); non-Rust/Markdown
grammars; incremental/cached maps; embedding or semantic indexing.
