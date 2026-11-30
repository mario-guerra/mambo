# SALSA-3-14 exit note — result-tree file-mode canonicalization

Builder exit note for `SALSA-3-14`. All work was executed under the
read-only discovery gate recorded first in
`docs/reports/phase-3/SALSA-3-14-discovery.md`; no implementation began
until every sub-ticket-01 acceptance criterion was demonstrably met with
a GO decision.

## What was built

Converged result trees are now publishable **by construction**: the
single result-tree capture seam canonicalizes regular-file modes to the
publishable set (644, or 755 for executables) and then runs the **same
strict archive validator the publish path uses** before the archive can
become a CAS artifact — so any unpublishable tree fails the run
deterministically at capture, with a diagnostic naming the offending
path and observed mode, and the request can never converge. Publish-time
validation is untouched and remains the independent fail-closed
backstop.

### The capture seam

`persist_test_report` (`crates/stage-runner/src/execution.rs`) is the
only producer of the `result-tree.v1` artifact (discovery §1 proved
single-writer status). On a passing test, between
`gitops::export_archive` and `put_artifact`, the seam now:

1. `archive::canonicalize_modes(&archive)` — walks the tar headers and
   rewrites every regular entry to exactly `0644`, or `0755` when any
   executable bit is set (checksum recomputed). Directories, pax
   headers, and all special entries pass through byte-identical;
   canonicalization never widens publishability.
2. `archive::validate_archive(&archive)` — the strict publish validator
   must accept the candidate. Rejection becomes
   `ExecutionFailure { taxonomy: Substantive, detail: "result tree is
   unpublishable: result-tree archive refused: …" }`, following the
   existing fail-closed precedent (the worktree-mutation guard in the
   same function). The engine turns a stage failure into
   `TerminalOutcome::Escalated` — `Directive::Converged` is unreachable
   (it additionally requires a result-tree artifact that was never
   written).

The existing `tar.umask=022` pin in `export_archive` (commit `6079ff1`)
remains the first line of defense; canonicalization plus the convergence
gate make publishability independent of git configuration behavior.

### Validator-reuse decision (documented wiring)

`gh → orchestration → stage-runner` is the existing dependency chain,
so the producing crate could not import `gh::validate_archive` without
a Cargo cycle, and no gh-aware composition root exists on the execution
path (the Restate endpoint binary lives in `orchestration`). Per the
dispatch's explicit allowance for intra-workspace dependency wiring, the
self-contained module `gh/src/archive.rs` was relocated **verbatim**
(git-tracked rename) to `stage-runner/src/archive.rs`, and
`gh/src/archive.rs` is now a one-line re-export
(`pub use stage_runner::archive::*;`):

- One implementation, zero duplicated rules: capture and publish run
  literally the same `validate_archive`.
- Every existing `gh::archive::…` path (publish admission at
  `publish.rs:340`, `admission.rs`, gh integration tests, salsa-cli)
  resolves unchanged; accepted-mode semantics are byte-identical.
- Manifest delta: exactly one intra-workspace edge
  (`gh/Cargo.toml` + `stage-runner = { path = "../stage-runner" }`,
  already inside gh's transitive closure). `Cargo.lock` gains only that
  recorded edge — **no new crates.io dependency, no new package**.
- The module's deps (`sha2`, `hex`, std) were already production deps
  of `stage-runner` at the locked versions.

One deliberate diagnostic improvement inside the shared validator: the
unsupported-entry refusal (symlink/hardlink/device/fifo/unknown) now
names the offending path and numeric mode
(`unsupported symlink entry "loop-link" (type flag '2', mode 777)`)
instead of only the kind — required for an actionable capture-phase
error. What is accepted or refused is unchanged.

### No shared-contract changes

No schema, migration, external payload, or evidence contract changed
(discovery §8: no frozen contract covers the archive format). The
`gh::archive` API surface is preserved identically through the
re-export, so no consumer tickets are needed — recorded here per the
plan's cross-boundary requirement.

## Test evidence

- **Unit (relocated module, `stage-runner/src/archive.rs`):**
  - `canonicalize_normalizes_regular_modes_to_the_publishable_set` —
    the exact SALSA-3-06 defect shape (`0664` entry, plus `0775` and
    setuid `4755`) is refused by strict validation before
    canonicalization and accepted after, with `664→644`, `775→755`,
    `4755→755`, `644` unchanged.
  - `canonicalize_is_identity_on_already_canonical_archives` —
    byte-identical output for canonical input.
  - `canonicalize_leaves_special_entries_for_the_validator_to_refuse` —
    a symlink survives canonicalization untouched and the validator
    refuses it naming path (`"loop-link"`) and mode (`777`).
  - `canonicalize_refuses_malformed_streams` — truncation and checksum
    corruption refuse instead of silently passing bytes through.
  - The validator's pre-existing suite (accepted shapes, pax paths,
    traversal/duplicate/mode/truncation refusals, canonical digest,
    materialize) moved with the module and passes unchanged.
- **Seam (`stage-runner/tests/execution_runner.rs`, real git
  workspace, Docker-free harness):**
  - `captured_result_tree_is_canonicalized_and_strictly_publishable` —
    a builder commit containing a `0664` file and a `0775` executable
    passes the test stage; the stored CAS archive passes
    `validate_archive`; the entries are exactly `FileMode::Regular`
    (644) and `FileMode::Executable` (755).
  - `unpublishable_result_tree_fails_capture_before_any_cas_write` — a
    committed symlink fails the run at capture: taxonomy
    `Substantive`, diagnostic contains the capture classification
    (`result tree is unpublishable`), the offending path
    (`"loop-link"`) and the observed numeric mode; **no**
    `application/x-tar` object reaches the CAS; cleanup still runs.
    With no Pass report and no result-tree artifact, the machine's
    converged transition (`machine.rs`, `AwaitTest`+`Pass`+artifact)
    is unreachable; the engine's existing scripted-driver test
    independently proves stage failures terminate `Escalated`.
- **Publish path preserved:** the full `gh` suite (46 unit tests,
  `dry_run` 6, `local_publication` 5, `http_api` 7, gated DB tests
  ignored as designed) passes unchanged through the re-export.

No database was touched: all new tests are pure in-memory/tempdir; the
pre-existing env-gated `#[ignore]` DB tests were left as-is.

## Append-only guarantee

The change acts only at creation time on new captures. `ExecutionCas`
still exposes only `get`/`put`; a capture refusal writes nothing. No
historical CAS artifact or evidence record is read, rewritten, or
repaired; defect request `01a21e37-…` stays refused by the unchanged
publish backstop.

## DoD (from `crates/`, toolchain 1.100.0)

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — all 66 test binaries green, 0 failures
  (ignored tests are the pre-existing env-gated live/DB suites).

## Honest limitations

- With the `tar.umask=022` pin already in place, `git archive` emits
  canonical modes at the seam today, so `canonicalize_modes` acts as a
  no-op belt there; its non-trivial transformations are proven at the
  unit level against crafted archives reproducing the historical
  defect bytes. The convergence gate (strict validation at capture) is
  the enforcement that would have caught SALSA-3-06's defect
  regardless.
- The unix-specific seam fixtures (symlink creation, chmod) are gated
  `#[cfg(unix)]`, matching the repository's existing platform
  assumptions; the tar-level unit tests are platform-independent.
- The known-bad historical request was not re-run or re-published
  (out of scope); its tree remains refused at publish.
