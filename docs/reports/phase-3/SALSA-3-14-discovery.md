# SALSA-3-14 discovery — result-tree capture seam and validator reuse

Read-only discovery gate for SALSA-3-14 (sub-ticket 01). Every finding
below is cited against the worktree at the ticket's base commit; no
source, manifest, schema, CAS data, or evidence record was modified
during discovery.

**Decision: GO** — implementation may proceed, with one documented
intra-workspace dependency edge (`gh → stage-runner`) and a verbatim
module relocation that preserves publish-path semantics byte-for-byte.
No escalation condition is met (details per criterion below).

## 1. The single authoritative result-tree capture seam

- **Function:** `persist_test_report` —
  `crates/stage-runner/src/execution.rs:1093`.
- **Crate/module:** `stage-runner`, `execution` module.
- **Inputs:** `&Prepared`, `&mut ExecutionDeps<'_>` (CAS + sinks),
  `&Path` (quiesced workspace), `success: bool`, `exit_code`,
  stdout/stderr bytes.
- **Output:** `Result<ExecutionReport, ExecutionFailure>`
  (`ExecutionReport` at `execution.rs`, `ExecutionFailure` at
  `execution.rs:298` — `taxonomy: FailureTaxonomy`, `detail: String`).
- **Callers (all of them):** exactly one — the test-stage arm of the
  runner at `crates/stage-runner/src/execution.rs:915`
  (`if stage == ExecStage::Test { return persist_test_report(…) }`).
- **Result-tree creation inside the seam:** on a passing test only,
  after the worktree-mutation fail-closed check
  (`execution.rs:1132–1147`, precedent for capture-time refusal,
  taxonomy `Substantive`), the tested `HEAD` is exported at
  `execution.rs:1155` via `gitops::export_archive`
  (`crates/stage-runner/src/gitops.rs:296` — `git -c tar.umask=022
  archive --format=tar <commit>`) and persisted at
  `execution.rs:1161–1166` as artifact `RESULT_TREE_ARTIFACT`
  (`"result-tree.v1"`, `execution.rs:54`) with media type
  `application/x-tar` (`execution.rs:55`).
- **Single-writer proof:** `RESULT_TREE_ARTIFACT` is `put` nowhere
  else (`grep RESULT_TREE_ARTIFACT` — orchestration only *reads* the
  digest: `machine.rs:348`, `engine.rs:242`); the only other
  production occurrence of `application/x-tar` is a `#[cfg(test)]`
  seeding fixture in `crates/salsa-cli/src/main.rs:4361`, not a
  producer. **No multiple-writer ambiguity.**

## 2. Builder output → archive → CAS → reference → convergence

1. Workload passes; quiesced workspace must be clean outside
   runner-owned dirs (`execution.rs:1132–1147`) or capture fails
   closed (`FailureTaxonomy::Substantive`).
2. `gitops::export_archive` (`gitops.rs:296–308`) produces the tar of
   the tested `HEAD` (tar.umask pinned 022 since commit `6079ff1`).
3. `put_artifact` (`execution.rs:968`) → `ExecutionCas::put`
   (`execution.rs:60–64`) → content-addressed store; the report
   carries the digest as `NamedDigest("result-tree.v1", …)`.
4. Driver bridge: `orchestration/src/execution/wiring.rs` invokes
   `run_execution_stage`; a runner `Err(ExecutionFailure)` becomes a
   `DriverFailure { taxonomy, detail }` (`engine.rs:71`).
5. Engine: stage `Err(failure)` **breaks the run** as
   `TerminalOutcome::Escalated` with diagnostic
   `"stage-failure ({taxonomy}): {detail}"`
   (`orchestration/src/execution/engine.rs:339–351`). A successful
   stage feeds the machine.
6. Convergence transition: `machine.rs:340–352` — only
   `Phase::AwaitTest` + `StageVerdict::Pass` + a present
   `result-tree.v1` digest yields `Directive::Converged
   { result_tree_digest }`; the engine then breaks
   `TerminalOutcome::Converged` (`engine.rs:451–453`).
- **Exact point where convergence can be prevented after validation
  failure:** returning `Err(ExecutionFailure)` from
  `persist_test_report` *before* the `put_artifact` at
  `execution.rs:1161` — the established worktree-mutation precedent.
  The run terminates `Escalated`; `Converged` is unreachable (no Pass
  report, no result-tree artifact).

## 3. `validate_archive` — signature, visibility, behavior, call sites

- **Signature:** `pub fn validate_archive(bytes: &[u8]) ->
  Result<ValidatedTree, ArchiveError>` —
  `crates/gh/src/archive.rs:78`. `ArchiveError(pub String)` with
  `Display` prefix `"result-tree archive refused: …"`
  (`archive.rs:63–71`). Fully `pub`, as are `FileMode`, `TreeFile`,
  `ValidatedTree`, `canonical_tree_digest`, `materialize`,
  `TREE_DIGEST_DOMAIN_TAG`.
- **Accepted regular-file modes:** exactly `0o644` → `FileMode::Regular`
  and `0o755` → `FileMode::Executable` (`archive.rs:149–152`); any
  other mode refuses the archive with a diagnostic carrying **both the
  relative path and the numeric mode**: `"{path:?} has non-canonical
  mode {other:o}; only 644 and 755 are publishable"`
  (`archive.rs:153–157`).
- **Special entries:** pax global (`g`) and extended (`x`) headers and
  directories (`5`) are accepted (`archive.rs:116–144`); symlinks,
  hardlinks, devices, FIFOs, and unknown type flags refuse the whole
  archive (`archive.rs:171–187`). The unsupported-entry diagnostic
  today names the kind and type flag but **not** the entry path/mode;
  the implementation will enrich it with path and numeric mode
  (acceptance semantics — what is accepted/refused — unchanged).
- **Call sites:** publish admission at `crates/gh/src/publish.rs:340`
  (step inside `admit_publication`, shared by real and dry-run paths);
  type consumers in `gh/src/admission.rs`, `gh/src/publish.rs`, gh
  integration tests (`dry_run.rs:14`, `scanners.rs:19`,
  `local_publication.rs:11`), and module unit tests
  (`archive.rs:394–640`).

## 4. Dependency analysis — validator reuse is acyclic (with relocation)

- Manifest facts: `gh/Cargo.toml` depends on `orchestration`;
  `orchestration/Cargo.toml` depends on `stage-runner`. The producer
  is `stage-runner` (§1). Therefore `stage-runner → gh` **and**
  `orchestration → gh` would both be Cargo cycles — direct reuse of
  `gh::validate_archive` from the producer is impossible, and no
  gh-aware composition root exists on the execution path (the Restate
  endpoint binary lives in `orchestration`).
- **Approved reuse path (no duplication, no new crates.io deps):**
  relocate `gh/src/archive.rs` verbatim to
  `stage-runner/src/archive.rs` and reduce `gh/src/archive.rs` to
  `pub use stage_runner::archive::*;`. Every existing `gh::archive::…`
  path (publish, admission, tests, salsa-cli) resolves unchanged to
  the *same single implementation* — the publish path and the capture
  seam literally share the validator.
- **Wiring:** one intra-workspace edge `gh → stage-runner`
  (`gh/Cargo.toml`), already inside gh's transitive closure via
  `orchestration` — no new reachability, acyclic by construction.
  The module's only non-std deps are `sha2` and `hex`, both already
  production deps of `stage-runner` at the workspace-locked versions —
  `Cargo.lock` gains no new package, only the recorded edge. This is
  the "intra-workspace dependency wiring" the ticket dispatch
  explicitly permits and requires documenting; it is recorded here and
  in the exit note.
- **No new crates.io dependency is required or introduced.**

## 5. Executable predicate and platform semantics

- Authority is the **git tree entry mode**, not host filesystem bits:
  git stores only `100644`/`100755` for regular files;
  `git archive` emits tar mode `0777 & ~tar.umask` for executables and
  `0666 & ~tar.umask` otherwise (documented at `gitops.rs:292–295`;
  umask pinned 022 → 755/644).
- At the tar level, the canonical predicate for capture-time
  canonicalization is `mode & 0o111 != 0` ⇒ executable ⇒ `0755`, else
  `0644` — matching `FileMode::from_git_mode`
  (`gh/src/archive.rs:35–42`).
- Platform note: tree modes are platform-independent; on unix the test
  fixtures can set the executable bit deterministically before commit
  (`std::os::unix::fs::PermissionsExt`), and the pure tar-level unit
  tests use the crafted-header helper (`archive.rs:399`, `entry(name,
  type_flag, mode, data)`), which is fully deterministic on all
  platforms.

## 6. Test seams and fixtures

- **Unit (validator/canonicalizer):** the module's own test suite
  moves with it (`archive.rs:394–640`); the `entry`/`archive` helpers
  craft arbitrary tar entries including non-canonical modes (`0o664`,
  `0o4755` already covered at `archive.rs:519–532`).
- **Seam/integration:** `crates/stage-runner/tests/execution_runner.rs`
  — Docker-free harness with a real git workspace
  (`Harness::new("test", WorkloadScript)`, `commit_file` at `:44`,
  `WorkloadScript` at `:365`, `failure()` at `:589`). Precedents: the
  passing-test capture assertions (`:744–806`) and the fail-closed
  dirtied-worktree test (`:811–828`).
- **Convergence refusal:** engine already proves stage
  `Err(DriverFailure)` terminates `Escalated`, never `Converged`
  (`engine.rs:1197` scripted-driver test); the seam tests prove the
  capture failure (no Pass report, no result-tree artifact), which
  makes `Directive::Converged` unreachable (`machine.rs:346–352`
  requires both).
- **Publish-path preservation:** gh tests (`dry_run.rs`,
  `local_publication.rs`, `scanners.rs`, `publish.rs` internals) stay
  untouched and must stay green through the re-export.

## 7. `.lockedfiles` audit of every candidate path

| Path | Status |
|---|---|
| `crates/stage-runner/src/archive.rs` (new) | unprotected |
| `crates/stage-runner/src/execution.rs` | unprotected |
| `crates/stage-runner/src/lib.rs` | unprotected |
| `crates/stage-runner/tests/execution_runner.rs` | unprotected |
| `crates/gh/src/archive.rs` | unprotected |
| `crates/gh/Cargo.toml` | unprotected |
| `crates/Cargo.lock` | unprotected |
| `docs/reports/phase-3/*` (this report, exit note) | writable docs path |

No glob in `.lockedfiles` (`contracts/schemas/*`, `contracts/tests/*`,
`docs/policies/*`, ADRs, phase-1 tickets, workflows, infra, dotfiles)
matches any of these. **No protected-path approval is required.**

## 8. Frozen-contract check

- `grep -rn "result-tree|x-tar" contracts/` is empty: no schema,
  stage contract, or frozen artifact contract describes the result-tree
  archive format. It is an internal CAS artifact convention documented
  only in code (`execution.rs:51–55`). Stage contracts
  (`contracts/stages/test.v0.json`) name expected outputs, not formats
  — unchanged.
- No schema, migration, external payload, or evidence contract
  changes. The `gh::archive` public API surface is preserved
  identically via re-export.

## 9. Append-only confirmation

- The fix acts only at creation time on **new** captures.
  `ExecutionCas` exposes only `get`/`put` (`execution.rs:60–64`);
  the artifact store `put` is content-addressed; no update/delete path
  exists or will be added. A capture-time validation failure writes
  nothing to the CAS (refusal happens before `put_artifact`,
  mirroring `execution.rs:1132–1147`). Historical artifacts — including
  defect request `01a21e37-…` — are untouched and stay refused at
  publish by the unchanged backstop.

## 10. Go/no-go per escalation condition

| Condition | Finding | Verdict |
|---|---|---|
| Dependency cycle | Producer is `stage-runner`; direct `→ gh` would cycle; resolved by verbatim relocation + re-export + one permitted intra-workspace edge, zero duplication | no escalation |
| Validator accessibility | fully `pub`; relocation keeps one implementation shared by capture and publish | no escalation |
| Multiple writers | exactly one producer (`persist_test_report`) | no escalation |
| Frozen contract | no contract covers the archive format; API preserved | no escalation |
| Protected paths | all touched paths unprotected (§7) | no escalation |
| New dependencies | none from crates.io; one intra-workspace edge, explicitly permitted and documented | no escalation |

**Decision: GO — proceed to SALSA-3-14-02.**
