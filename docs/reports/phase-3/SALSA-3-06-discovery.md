# SALSA-3-06 discovery report (sub-ticket 01 — read-only gate)

Verified-facts report for the publish dry-run builder. Every claim below
was read from the current tree on branch `build/salsa-3-06` (base commit
`e9f87e1`). No repository file was modified during discovery. Citations
are `file:line` against that tree.

## 1. `.lockedfiles` status

`.lockedfiles` (repo root) freezes `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `.lockedfiles`, `.gitignore`, `AGENTS.md`.

Every candidate path for this ticket is outside those globs:
`crates/gh/src/publish.rs`, `crates/gh/tests/*`,
`crates/salsa-cli/src/main.rs`, `docs/reports/phase-3/*`, and
`docs/audit/remediation-plan-2026-11-29.md`. **No protected-file conflict
exists.**

## 2. The publish-path call graph (end to end)

CLI boundary — `crates/salsa-cli/src/main.rs`:

- `Command::Publish { request_id, target, json }` (main.rs:134–144),
  dispatched at main.rs:362–366 to `publish_command` (main.rs:2280).
- Pre-pipeline, in order (all read-only): request-id parse
  (main.rs:2281), local-target path resolution via
  `local_publish_repository()` for the default `local` target
  (main.rs:2291–2300, fn at 2475), `FACTORY_WRITER_DATABASE_URL`
  (main.rs:2302), whole-chain evidence verification
  `verify_chain_database_url` (main.rs:2310), evidence records
  `get_by_request_id_database_url` (main.rs:2325; empty →
  `NOT_FOUND_EXIT_CODE` = 2, main.rs:64), identity policy
  (main.rs:2336), repo root (main.rs:2343), `ScannerConfig::resolve`
  (main.rs:2356), and — `github` target only — `GitHubAppConfig::load`,
  `read_private_key_pem`, `HttpGitHubApi::new`, remote URL
  (main.rs:2364–2391).
- Pipeline call: `publish(PublishContext { .. })` (main.rs:2420–2428).
- Success: `write_local_envelope` (main.rs:2498, local-only envelope
  file write — a **write channel** dry-run must not reach) then
  `emit_publication_facts` (main.rs:2516) → `ExitCode::SUCCESS`.
- Failure: `eprintln!("publish failed: {error}")` → `ExitCode::FAILURE`
  (main.rs:2455–2468). Pre-pipeline refusals print
  `publish refused: …` → `FAILURE`.

Pipeline — `crates/gh/src/publish.rs`, `publish()` (publish.rs:185):

1. Authorization `policy.require(ORCHESTRATION_PRINCIPAL, OpenPr)`
   (publish.rs:186–191) — read-only.
2. Result-tree claim `repo.claimed_digest` (publish.rs:197–207) — read.
3. Replay lookup `publications.get` (publish.rs:209–228): same digest →
   return durable facts (`reused: true`); different digest →
   `Conflict`. Read-only.
4. Verifying CAS read of the archive (publish.rs:229–246) — read.
5. Digest-anchored final-operation lookup (publish.rs:247–252) — read.
6. Terminal execute envelope checks: declared v2, accepted,
   result-tree measure equals claim, passing test stage
   (publish.rs:254–281, helper `terminal_execute_envelope` at 705) —
   pure.
7. Sole ticket digest + CAS read + `ticket_title` → PR title
   (publish.rs:282–296, helpers at 729/752) — read.
8. Sole target binding via `parse_sole_target`; GitHub-only repository
   equality against `config.repository` (publish.rs:297–313) — pure.
9. `validate_archive` + `canonical_tree_digest` (publish.rs:314–317) —
   pure.
10. `consumption_approvers` (approvals reads) +
    `render_publication_comment` (publish.rs:319–328, helpers at
    775/800) — read/pure.
11. Target dispatch (publish.rs:330–356). **Steps 1–10 are the shared,
    source-verified read-only admission prefix.** All writes are at or
    after step 11:
    - Local arm → `publish_local` (publish.rs:510): calls
      `admit_and_push_branch` then `publications.insert` — writes:
      git push, publication record.
    - GitHub arm → `mint_credential` (publish.rs:360, **the
      `credential_mints` row**), `publish_with_token` (publish.rs:565:
      branch push, `create_draft_pull_request`, `create_issue_comment`,
      `publications.insert`), `finalize_credential` (revocation).

Git phase — `admit_and_push_branch` (publish.rs:425–499):

- Read-only prefix: tempdir + `init_repo` (431–434), `fetch` of the
  pinned base (438–442), `remote_tree_files` (443–447),
  `admission::evaluate` (SALSA-3-05 guards, admission.rs:19) at 448,
  `scan::evaluate` (SALSA-3-02, scan.rs:141) at 452, then
  `ls_remote_head` (455) and — when the branch exists — `fetch` +
  `remote_tree_files` + digest comparison → adopt or `Conflict`
  (456–474). `git fetch`/`ls-remote` never mutate the remote
  (gitwork.rs:113/126).
- Write suffix: `materialize` + `commit_worktree` + `push_commit`
  (477–497). **The safe read-only extraction boundary inside the git
  phase is immediately before `materialize` (publish.rs:481).**

**Conclusion: a safe pre-write extraction seam exists** — steps 1–10 of
`publish()` plus the guard/adoption prefix of `admit_and_push_branch`.
No escalation is required on this point.

## 3. CLI output, JSON, refusal, and exit-status conventions

- Human output: `println!` sentences; local target appends
  review/merge instructions (main.rs:2516–2599).
- JSON: `serde_json::json!({ .. })` printed on one line with
  snake_case keys: `status` (`published`/`adopted`), `request_id`,
  `result_tree_digest`, `branch`, `head_sha`, `target`, `pr_number`,
  `pr_url`, `comment_id`, `evidence_path` (main.rs:2524–2537).
- Refusals/errors: `eprintln!("publish refused: …")` /
  `publish failed: {error}` with `ExitCode::FAILURE`; missing evidence
  → exit code 2 (main.rs:2325–2328). `PublishError::Admission`
  displays as `publication admission refused: …` (publish.rs:148).
- **JSON contract status:** no schema under `contracts/schemas/`
  covers CLI publish output (only evidence/request/stage-contract
  schemas exist); no external consumer pins it. The dry-run `--json`
  shape is a new, additive output for a new flag — **not a frozen
  contract; implementation may proceed.** The existing publish JSON
  shape will not change.

## 4. Test observability for every no-side-effect invariant

- GitHub write calls: in-process `FakeApi` recorder
  (`crates/gh/tests/publication.rs:243–268` state: `mint_calls`,
  `revoke_calls`, `created_pulls`, `created_comments`).
- git push / repository refs & content: `refs_of()` full-ref snapshot
  (local_publication.rs:97–110) and `remote_branch_head`
  (publication.rs:168); working-clone HEAD/index/worktree checks
  (local_publication.rs:193–231).
- Credential-mint rows: `CredentialLedger::audit_rows()`
  (persistence.rs:220) over `credential_mints`.
- Publication records: `PublicationLedger::get/all`
  (persistence.rs:351/362).
- Evidence state: `get_by_request_id_database_url` record count (the
  pipeline never appends evidence — publish.rs module docs, line 15).
- Guard-refusal fixture: undeclared deletion
  (local_publication.rs:283–301) refuses in `admission::evaluate`
  with an unchanged ref set and without spawning scanners.
- DB-gated tests are `#[ignore]`d and run against a disposable
  database created/dropped per test (publication.rs:48–115) —
  compliant with the E3-06/E3-07 hygiene rules.

## 5. Prerequisites at this ref

- SALSA-3-05 guards: `crates/gh/src/admission.rs` (evaluate at :19),
  invoked at publish.rs:448. Present and merged.
- SALSA-3-08: `PublishTarget` enum (publish.rs:72), extracted
  `admit_and_push_branch` (publish.rs:425), `PublicationTarget` +
  nullable PR columns (persistence.rs:62/89, migration
  `gh/0002_publication_target.sql`), `--target` ValueEnum default
  `local` (main.rs:245–253). Present and merged (`d1db714`).
- Remediation row 1.7: `docs/audit/remediation-plan-2026-11-29.md:43`,
  status `OPEN`, dispute framing at :30. Writable (not locked).
- Exit-note convention: `docs/reports/phase-3/SALSA-3-0N-exit-note.md`.
- DoD commands: `crates/Makefile` — `cargo fmt --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, from `crates/`, toolchain 1.100.0
  (`crates/rust-toolchain.toml`).

## 6. Dry-run design facts and dispositions (source-anchored)

- Entry: new `--dry-run` flag on the existing `Command::Publish`
  (clap, alongside `--json`/`--target`), routed inside
  `publish_command` after the identical pre-pipeline prerequisite
  loading, so every existing refusal message and exit status is
  preserved verbatim.
- `gh` gains a read-only planning entry (`plan_publish`) that reuses
  the extracted steps 1–10 admission prefix (shared with `publish()`,
  ordering unchanged) plus the extracted read-only git-phase prefix
  (guards + branch adoption probe), then constructs an ephemeral
  `PublicationIntent` instead of dispatching writes. The intent target
  type carries no `GitHubApi` handle: the dry-run path cannot mint or
  call GitHub **by construction**.
- Commit message (publish.rs:489) and PR body (publish.rs:594–597)
  are extracted into shared helpers so the rendered intent is
  byte-identical to what real publication would write.
- PR base branch: the real path resolves it via
  `api.default_branch(token)` (publish.rs:590) **under a minted
  credential**. A dry-run cannot mint, so the rendered base is the
  pinned base ref from the target binding (the commit base,
  publish.rs:297–313), with the PR base noted as "repository default
  branch, resolved at publish time". Recorded as an intentional,
  documented divergence — not a parity gap in validation.
- GitHub-target guard evaluation fetches the pinned base without a
  token. Against test harness remotes (local bare paths) this works;
  against a private GitHub remote an anonymous fetch fails → the
  existing fail-closed `Admission` refusal (publish.rs:438–442) with
  zero side effects. Documented limitation, consistent with the
  zero-mint requirement.
- Replay (step 3): dry-run of an already-published identical digest
  renders "a real publish would adopt the existing durable
  publication"; digest mismatch surfaces the same `Conflict`.
- Scanner hosts: gitleaks/cargo-deny are absent on this host; the
  non-DB tests will use empty/refused change sets exactly like
  `local_publication.rs` (header comment, lines 1–8), so no scanner
  binary is spawned.

## 7. Gate verdict

No frozen CLI JSON contract, no locked-path requirement, no missing
SALSA-3-05/SALSA-3-08 prerequisite, and a safe pre-write extraction
seam exists at both required boundaries. **Implementation may proceed
with no frozen-contract conflict.** Accepted by the builder as
designated reviewer for this non-interactive run; this report is the
decision record.
