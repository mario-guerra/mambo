# SALSA-3-08 Discovery Report — Local Publication Path

**Sub-ticket:** SALSA-3-08-01 (read-only publication-path discovery)
**Base commit:** `c53ac39` (main)
**Status of implementation:** DEFERRED. This report records verified facts
only; no source, test, config, schema, contract, or manifest file was
created, modified, or deleted. The sole change in this commit is this file.

Every `file:line` citation below was verified by reading the cited lines in
this worktree. Paths are relative to the repository root.

---

## 1. Locked-file confirmation

`.lockedfiles` (read in full, 18 lines) matches: `contracts/schemas/**`,
`contracts/tests/**`, `docs/policies/**`,
`docs/architecture/reference-architecture.md`, `docs/architecture/adr/**`,
`docs/critiques/**`, `docs/tickets/phase-1/**`, `.agent/workflows/**`,
`.github/workflows/**`, `infra/plane-b/**`, `.lockedfiles`, `.gitignore`,
`AGENTS.md`.

**None of the files the local-publication work must touch are locked**:
`crates/**` (including `crates/gh/migrations/` and
`crates/salsa-cli/src/migrate.rs`), `config/github-app.v1.toml`,
`infra/compose/README.md`, and `docs/reports/phase-3/` are all unlocked.
`contracts/stages/*.json` is unlocked but irrelevant here;
`contracts/schemas/**` is locked and — see §7 — is **not crossed** by this
work. No ESCALATE condition was found.

## 2. Publisher inventory (`crates/gh/src/publish.rs`, 736 lines)

| Symbol | Location | Fact |
|---|---|---|
| module doc | publish.rs:1–43 | Pipeline overview; "publication appends nothing to the evidence chain" (publish.rs:10–11, ticket N9.1) |
| `publication_marker` | publish.rs:45 | Deterministic idempotency marker `salsa-publication: <request-id>` |
| `publication_branch` | publish.rs:50 | Branch name `salsa/<request-id>` — already target-neutral |
| `PublishContext` | publish.rs:57–72 | Fields: `request_id`, `config: &GitHubAppConfig`, `policy`, `api: &dyn GitHubApi`, `remote_url: &str`, `pool`, `evidence`, `scanners` |
| `PublicationFacts` | publish.rs:75–80 | `{ record: PublicationRecord, reused: bool }` |
| `PublishError` | publish.rs:85–112 | Variants: Authorization, Admission, Conflict, GitHub, Git, Store, Mint, RevocationFailure, Io |
| `publish` | publish.rs:150 | Entry point; gate order detailed in §9 |
| `publish_with_token` | publish.rs:341 | Git/GitHub side-effect half; tempdir workdir at publish.rs:352–354 |
| `admission::evaluate` call | publish.rs:369 | SALSA-3-05 deletion guard, runs before any materialization/commit/push |
| `scan::evaluate` call | publish.rs:373 | SALSA-3-02 scanners, same pre-mutation seam |
| record insert | publish.rs:514–530 | `publications.insert(&record)` only after branch + PR + comment exist |
| `terminal_execute_envelope` | publish.rs:537 | v2 execute-envelope acceptance checks |
| `sole_ticket_digest` | publish.rs:561 | Exactly-one-ticket rule |
| `ticket_title` | publish.rs:584 | PR title derivation from ticket bytes (target-neutral) |
| `render_publication_comment` | publish.rs:632 | Pure function producing the deterministic evidence-envelope markdown (marker, stage table, approvals, digest, verify commands) |

GitHub-specific steps inside `publish`/`publish_with_token`: target-binding
repository check (publish.rs:262–272, compares `parse_sole_target(...)
.repository` against `context.config.repository`), credential mint/finalize
(publish.rs:287, 314), draft-PR create-or-adopt (publish.rs:424–460),
comment create-or-adopt (publish.rs:462–512). Everything upstream of the
mint — authorization, claim, replay, CAS reads, envelope checks, archive
validation, approvers, comment rendering — is target-neutral, as are the
in-tempdir Git steps (fetch, guards, materialize, commit, push).

## 3. Git plumbing inventory (`crates/gh/src/gitwork.rs`, 487 lines)

All commands run as `git -C <throwaway tempdir>` with a hermetic
environment (`GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`, `HOME`/XDG
pointed into the workdir) via `run_git_raw` (gitwork.rs:43). Token handling:
`TOKEN_ENV = "SALSA_GITHUB_INSTALLATION_TOKEN"` (gitwork.rs:19) with a
per-invocation credential helper; the token parameter is
`Option<&SecretToken>` throughout — **tests already pass `None` against
local-path remotes**, so tokenless local operation is proven by the existing
suite.

| Function | Location | Mutates target repo? | Local-path suitability |
|---|---|---|---|
| `init_repo` | gitwork.rs:101 | No (tempdir only) | N/A |
| `fetch` | gitwork.rs:113 | No (reads objects) | Works with plain paths; see pinned-SHA caveat below |
| `ls_remote_head` | gitwork.rs:126 | No | Works with plain paths |
| `push_commit` | gitwork.rs:146 | **Yes — the only mutation**: refspec `{commit}:refs/heads/{branch}`, never force (gitwork.rs:146–158) | Creates a new ref + objects only; never touches the target's working tree, index, HEAD, or existing refs |
| `commit_worktree` | gitwork.rs:163 | No (tempdir only) | N/A |
| `commit_identity` | gitwork.rs:201 | No | N/A |
| `remote_tree_files` | gitwork.rs:219 | No (`ls-tree -r -z` + `cat-file`; refuses non-blob/non-canonical modes) | N/A (operates on fetched objects) |
| `rev_parse` | gitwork.rs:252 | No | N/A |

**Non-mutation argument for a `local` target:** the transport layer is
already remote-URL-agnostic (tests use local bare-repo paths natively,
gh/tests/publication.rs:138–152). The only write ever issued against the
target is `git push <remote> <commit>:refs/heads/salsa/<id>` of a branch
that must not pre-exist with different content (conflict check at
publish.rs:378–391). Pushing a *new* ref into a repository — bare or a
working clone — does not modify its working tree, index, HEAD, or any
existing branch; Git itself additionally refuses pushes to a checked-out
branch by default, and the publisher never pushes to an existing branch
(adoption pushes nothing; divergence fails closed).

**Verified caveat (implementation design point, not an escalation):**
fetching the pinned base by 40-hex SHA requires the serving repository to
allow unadvertised-SHA wants. The in-crate test fixture sets
`uploadpack.allowAnySHA1InWant` explicitly with the comment "Allow fetching
pinned, unadvertised commits by sha, as GitHub does"
(gitwork.rs:280–296; also gh/tests/publication.rs:143–152, which sets
`allowAnySHA1InWant` and `allowTipSHA1InWant`). A local target repository
without that config may refuse the pinned-base fetch. The implementation
ticket must either (a) document/require the config, (b) fetch a containing
ref and `rev_parse`/verify the pinned SHA locally, or (c) set the config on
a factory-owned local target at creation. The existing test helper proves
option (a) works.

## 4. CLI inventory (`crates/salsa-cli/src/main.rs`, 5948 lines)

- `Command::Publish { request_id, json }` — clap derive, main.rs:125–133.
  **No `--target` argument exists.**
- Dispatch: main.rs:342 (`Some(Command::Publish …) => publish_command(…)`).
- `publish_command` — main.rs:2253–2400. Order: UUID parse → `database_url()`
  (main.rs:369; env `FACTORY_WRITER_DATABASE_URL`, main.rs:57) → chain
  verification (`verify_chain_database_url`, main.rs:2270; defined at
  crates/evidence/src/lib.rs:531) → evidence fetch
  (`get_by_request_id_database_url`, main.rs:2285; evidence/src/lib.rs:538)
  → identity policy load → repository root from cwd →
  `GitHubAppConfig::load` (main.rs:2313) → private key read (main.rs:2321)
  → `ScannerConfig::resolve` (main.rs:2330) → `HttpGitHubApi::new`
  (main.rs:2336) → **`remote_url = format!("https://github.com/{}.git",
  config.repository)` hardcoded (main.rs:2343)** → tokio runtime →
  `publish(PublishContext { … })` (main.rs:2359).
- Doc comment, main.rs:2248–2252: "The remote is always the configured
  repository on github.com — publication has no target override." This is
  the sentence the implementation must falsify.
- `emit_publication_facts` — main.rs:2400. JSON output fields: status,
  request_id, result_tree_digest, branch, head_sha, **pr_number, pr_url,
  comment_id**. The three `pr_*` fields have no local meaning; the JSON
  shape is a compatibility consideration when the default flips to `local`.
- `gather_credentials_report` — main.rs:2539 (consumes
  `PublicationLedger::new(pool).all()` around main.rs:2565–2588).
- `migrate_command` — main.rs:373; env `FACTORY_MIGRATE_DATABASE_URL`
  (main.rs:58).
- **Caller scan:** no automation invokes `salsa publish`. A repo-wide search
  of docs/, infra/, .agent/, config/, contracts/ found only phase-2 ticket
  prose (docs/tickets/phase-2/SALSA-2-13:151,276,281;
  SALSA-2-15:57,90), the audit plan (docs/audit/remediation-plan-2026-11-29.md:43),
  and a comment in config/github-app.v1.toml:4. The compose stack
  (infra/compose/docker-compose.yml) defines no publish service. **The
  default-flip blast radius is operators and docs only.**

## 5. Configuration inventory (`crates/gh/src/config.rs`, 337 lines)

- `GitHubAppConfig` — config.rs:21–35: `version`, `app_id`,
  `installation_id`, `repository`, `api_base_url`.
- Loaded from `config/github-app.v1.toml`
  (`GITHUB_APP_CONFIG_RELATIVE_PATH`, config.rs:13); `load` at
  config.rs:140.
- **Strict unknown-field refusal**: the `KNOWN` field array
  (config.rs:73–81) causes any unknown key to be rejected, and `version`
  must be exactly 1. A `target`/local-path key **cannot** be added to the
  v1 file compatibly. The clean seams are a CLI `--target` flag plus a new
  configuration source (new file or env var) for the local target's
  repository path; `config/github-app.v1.toml` is unlocked but should stay
  GitHub-only.
- Private key comes only from `SALSA_GITHUB_APP_PRIVATE_KEY_PATH`
  (config.rs, env-only by design); test `committed_registered_config_loads`
  (config.rs:280) asserts the committed config parses.
- A `local`-target run must not require this file or key at all — today
  `publish_command` loads both unconditionally (main.rs:2313, 2321), so the
  CLI must gate GitHub config/key/API construction on the resolved target.

## 6. Persistence inventory

**Struct** (`crates/gh/src/persistence.rs`): `PublicationRecord` —
persistence.rs:61–71: `request_id`, `result_tree_digest`, `branch`,
`head_sha`, **`pr_number: i64`, `pr_url: String`, `comment_id: i64` (all
non-optional)**, `created_at`. `PublicationLedger` — persistence.rs:289;
`insert` :300, `get` :319, `all` :330; column list `PUBLICATION_COLUMNS` at
persistence.rs:268. `CredentialLedger::audit_rows` — persistence.rs:191
(the zero-mint audit seam).

**Schema** (`crates/gh/migrations/0001_credential_audit.sql`):
`publication_records` at lines 63–73 —
`pr_number BIGINT NOT NULL CHECK (pr_number > 0)`,
`pr_url TEXT NOT NULL CHECK (pr_url <> '')`,
`comment_id BIGINT NOT NULL CHECK (comment_id > 0)`.
**No `target` column exists.** Insert-only posture: `REVOKE ALL … FROM
PUBLIC; GRANT SELECT, INSERT … TO factory_writer` (lines 83–87) — no
UPDATE/DELETE grants (immutability proven by
gh/tests/credential_store.rs, UPDATE/DELETE-refusal assertions ~:302–303).

**The central migration problem:** a local publication has no PR and no
comment, so the three `NOT NULL` + `CHECK` columns cannot hold, and target
identity is unrepresented.

## 7. Migration matrix (required by the plan)

| Question | Verified answer |
|---|---|
| How are migrations discovered? | **They are not discovered — they are explicitly registered.** `REGISTRY: &[EmbeddedMigration]` with `include_str!` entries, crates/salsa-cli/src/migrate.rs:12–41; `gh/0001_credential_audit.sql` registered at migrate.rs:38–39. |
| Is registration test-enforced? | Yes. `registry_contains_every_workspace_migration` (migrate.rs:255) enumerates `crates/*/migrations/*.sql` on disk and fails if any file is unregistered or any entry drifts. Adding `crates/gh/migrations/0002_*.sql` **requires** a matching REGISTRY entry, and the test proves it. |
| Fresh install | `salsa migrate` applies all registry entries in registry order inside per-migration transactions, under advisory lock 9_002_003, recording sha256 in `factory_schema_migrations` (migrate.rs:74 onward). A new `gh/0002` appended after `gh/0001` applies in order on an empty database. |
| Upgrade from applied 0001 | Incremental: already-applied identities are skipped after sha256 drift check; only 0002 runs. The exact pattern is proven by `migration_path_widens_artifact_provenance_after_applied_0001` (migrate.rs:~330) for artifact-store 0001→0002 — directly analogous. |
| Old-row backfill | Existing `publication_records` rows are all GitHub publications. `ALTER TABLE … ADD COLUMN target TEXT NOT NULL DEFAULT 'github'` backfills them correctly by DEFAULT. |
| Relaxing the PR columns | `ALTER COLUMN pr_number/pr_url/comment_id DROP NOT NULL` plus replacement CHECKs tying nullability to target (e.g. `(target = 'github') = (pr_number IS NOT NULL)`) is additive DDL run by the migrate role; the insert-only grant model (0001 lines 83–87) is unaffected because migrations run as the DDL owner (ADR-0009). |
| Correction policy | ADR-0009 (docs/architecture/adr/ADR-0009-*, read in full): applied migrations are immutable; "corrections are new files"; the embedded registry makes unregistered migrations unrepresentable. A new `gh/migrations/0002_publication_target.sql` + one REGISTRY entry is the blessed path. |
| Locked-path crossing | None. `crates/gh/migrations/`, `crates/salsa-cli/src/migrate.rs` are unlocked. `contracts/schemas/**` (locked) contains request/evidence envelope JSON schemas, not the Postgres publication schema — **no frozen contract is crossed; no ESCALATE**. |

**Persistence conclusion: Implementation-ready.** The supported path is an
additive, unlocked migration `gh/0002` (add `target` with DEFAULT
`'github'`; make the three PR columns nullable with target-tied CHECKs) plus
a REGISTRY entry, plus code changes in unlocked `persistence.rs`
(`PublicationRecord.target: String`, `Option<i64>/Option<String>` PR
fields) and its readers (§8).

## 8. Producer/consumer scoping of `PublicationRecord`

Workspace-wide search for `PublicationLedger|PublicationRecord|
publication_records` found every producer/consumer in-repo:

| Site | Role | Impact of target-aware record |
|---|---|---|
| publish.rs:174–189 (`publications.get` replay), :514–530 (insert) | Producer + replay reader | Must set `target`; replay compare already digest-based |
| crates/gh/src/check.rs — `PublicationObservation` :20, `credentials_report` :52, verification ~:175–195 | Consumer | Verification logic reads digest/claim/envelope presence, **not** `pr_number`/`pr_url`/`comment_id` — mechanical struct update only |
| crates/salsa-cli/src/main.rs:2539–2616 (`gather_credentials_report` via `PublicationLedger::all`) | Consumer | Mechanical update |
| main.rs:2400 (`emit_publication_facts`) | Renderer | Must render target; `pr_*` JSON fields become conditional — named compatibility risk, but §4 shows no automation consumes this JSON |
| gh/tests/publication.rs, gh/tests/credential_store.rs (~:239–310 round-trip + immutability) | Tests | Updated alongside |

No other crate in the workspace (members list, crates/Cargo.toml:1–18)
touches these symbols.

## 9. End-to-end trace and side-effect ordering

`salsa publish <request-id>` today: CLI preamble (§4) → `publish`
(publish.rs:150) in this order:

1. `policy.require(ORCHESTRATION_PRINCIPAL, Action::OpenPr)` — publish.rs:152
2. claimed digest from execution state — :159+
3. durable replay: `publications.get` — identical digest ⇒ `reused: true`
   (:174–189); different ⇒ `Conflict`
4. CAS read + digest verification — :193+
5. digest-anchored final operation — :215
6. terminal v2 execute-envelope checks — :225+ / :537
7. sole ticket digest → ticket bytes → `ticket_title` — :249, :584
8. target binding vs configured repository — :262–272
9. archive validation + canonical tree digest — :274+
10. approvers + `render_publication_comment` — :280+, :632
11. `mint_credential` (credentials.rs:60) → `publish_with_token` (:341) →
    `finalize_credential` (credentials.rs:107) always runs (:314–338)

Inside `publish_with_token`: tempdir (:352–354) → `init_repo` → fetch
pinned base → `remote_tree_files` → **`admission::evaluate` (:369) and
`scan::evaluate` (:373) before any materialization/commit/push/GitHub
mutation** → `ls_remote_head` create-or-adopt (:377–391; identical content
adopts, different content ⇒ `Conflict`, nothing pushed) → materialize +
`commit_worktree` + `push_commit` (:398–420) → draft-PR create-or-adopt
(:424–460) → comment create-or-adopt (:462–512) → `publications.insert`
(:514–530).

**Scenario orderings (verified against the code and tests):**

1. *Invalid local configuration* — must refuse in the CLI before any pool,
   mint, or Git process (pattern: main.rs:2313–2335 config/key failures).
2. *Admission/scanner rejection* — guards run at publish.rs:369/373 after
   mint but before any push/PR/comment/record; credential is still revoked
   (:314–338). A local path reaches the same seam with **no mint at all**.
3. *Branch collision, different content* — `Conflict` at :384–391; no push,
   no PR, no comment, no record; remote branch untouched (test
   `an_existing_branch_with_different_content_fails_closed`,
   gh/tests/publication.rs:821).
4. *Success* — push → PR → comment → record insert → revoke (test
   `publish_creates_branch_draft_pr_comment_record_and_revokes`,
   publication.rs:589).
5. *Idempotent re-run* — durable record replay (:174–189, no mint, no Git)
   or identical-content branch adoption (:378–383, nothing pushed; test
   publication.rs:762).
6. *Git failure* — `PublishError::Git`; no record; revoke still runs.
7. *Record-write failure after push/PR/comment* — `PublishError::Store`;
   branch/PR/comment exist without a record; the next run re-enters
   create-or-adopt, adopts them, and inserts the record — recovery is
   idempotent by construction (ordering at :514–530). No compensation
   logic exists or is needed.
8. *Authorization refusal* — happens before any store or remote I/O
   (test `authorization_is_refused_before_any_store_or_remote_io`,
   publication.rs:1006–1024: lazy unconnectable pool + nonexistent remote;
   asserts `mint_calls == 0`).

A `local` target preserves orderings 1–3 and 5–7 verbatim minus the
mint/PR/comment steps; ordering 4 becomes push → envelope output (§10) →
record insert.

## 10. Evidence-envelope output resolution

- **Current ownership:** `render_publication_comment` (publish.rs:632) is a
  pure function; its output is delivered only as a PR comment via
  `GitHubApi::create_issue_comment` (publish.rs:462–512). Publication
  appends nothing to the evidence chain (publish.rs:10–11); the durable
  publication fact lives in `publication_records`, and the chain itself is
  consulted read-only (main.rs:2270, 2285).
- **Resolved proposal for `local`:** keep rendering in the publisher
  (reuse publish.rs:632 unchanged); for the local target, return the
  rendered body in `PublicationFacts` and have the CLI
  (`emit_publication_facts`, main.rs:2400 — the existing rendering owner
  for operator output) write it as a file next to the operator's review
  path and/or print it. All inputs are durable (evidence chain + CAS), so
  the body is re-renderable on demand; retention equals the retention of
  its durable inputs, and the operator access path is the printed file
  path/branch name plus the existing `salsa verify-*` commands already
  embedded in the comment body.
- **Side-effect ordering:** envelope output occurs after the push and
  before the record insert, mirroring today's comment-before-record
  ordering (publish.rs:462→514), so a record never exists without its
  envelope artifact.

## 11. Zero-GitHub proof seams (for future tests)

- `PublishContext.api` is `&dyn GitHubApi` (publish.rs:61); the trait
  (crates/gh/src/api.rs:129) has 7 methods; prod impl `HttpGitHubApi`
  (api.rs:193).
- The scripted `FakeApi` (gh/tests/publication.rs:252, impl :264) counts
  `mint_calls`/`revoke_calls` (:242–243, :268, :279) and records created
  PRs/comments — the exact mechanism for asserting **zero GitHubApi calls
  and zero mints** on the local path (a panicking or counting fake).
- Database-level proof: `CredentialLedger::audit_rows`
  (persistence.rs:191) must show no mint row for a local publication.
- Tokenless Git: `token: Option<&SecretToken>` with `None` already
  exercised against local-path remotes (gitwork.rs tests; publication.rs
  helpers `seeded_remote` :138, `run_publish` :555).
- Admission-guard inheritance tests can reuse the pure in-memory fixtures
  of crates/gh/src/admission.rs (e.g.
  `rejects_undeclared_deletions_in_lexical_order`, admission.rs tests
  ~:310+) — no frozen contract tests are touched.

## 12. Cargo-manifest facts

- `crates/gh/Cargo.toml` (read in full): already depends on `tempfile`,
  `tokio` (with `process`), `sha2`, `hex`, `toml`, `sqlx`, `uuid` — every
  capability the local path needs. **No new dependency required.**
- `crates/salsa-cli/Cargo.toml` (read in full): `clap` (derive), `gh`,
  `sqlx`, `tokio`, `uuid` present. **No new dependency required.**
- Workspace `crates/Cargo.toml`: 15 members, resolver 3,
  `unsafe_code = "forbid"`. `crates/Cargo.lock` present (≈111 KB) — no
  lockfile change expected for a dependency-free implementation.

## 13. Documentation and ADR/SCOPE facts

- **ADR-0010** (read in full; locked, normative): golden path requires no
  GitHub and exactly one secret (ADR-0010:50); publication is a
  **two-target abstraction** with **`local` (the default)**
  (ADR-0010:54–55) pushing `salsa/<request-id>` without touching the
  working tree or existing branches, fail-closed on collision, same
  admission gates, chain-recorded with target identified; golden path
  summary at ADR-0010:136.
- **ADR-0009** (read in full; locked): migrations run via `salsa migrate`,
  per-crate files, embedded registry, immutable once applied, corrections
  are new files.
- **SCOPE.md** (docs/tickets/phase-3/SCOPE.md): Amendment A2 at :21–26
  (zero-GitHub golden path, `local` default, GitHub App demoted to opt-in
  `github` target); W0-8 definition at :116–127 (two-target abstraction,
  guards cover both targets from day one, placed in W0 because W0-5/W0-6
  rework publish admission); W2 stance at :147–158 (`local` golden path is
  the default and not a prerequisite for W2).
- **infra/compose/README.md** (read in full, 134 lines): sections today —
  Configure (:8–16, `.env` from `.env.example`; the one model secret is
  `SALSA_MODEL_GATEWAY_API_KEY`, infra/compose/.env.example:5–6), Bring up
  and check (:18–43 incl. endpoint table), Planning dispatch services
  (:47–60, submission via intake on 127.0.0.1:3000), Evidence-chain
  verification (:62–75), volume-rename sections (:77–120), Tear
  down/Reset (:122–134). **No GitHub App section and no publish/review
  walkthrough exist** — the golden-path walkthrough (clone → one model
  secret → compose up → submit → review branch locally) and an optional
  "team operation: GitHub App" section are new content for the
  implementation ticket. The GitHub App registration prose currently lives
  only in config/github-app.v1.toml:1–10 comments.

## 14. Proposed implementation-file inventory

| File | Disposition | Reason |
|---|---|---|
| `crates/gh/migrations/0002_publication_target.sql` | **create** | `target` column + PR-column nullability (§7) |
| `crates/salsa-cli/src/migrate.rs` | **modify** | REGISTRY entry (test-enforced, migrate.rs:255) |
| `crates/gh/src/persistence.rs` | **modify** | `PublicationRecord` target + optional PR fields; column list :268 |
| `crates/gh/src/publish.rs` | **modify** | Target-neutral split: shared gate pipeline + per-target delivery tail |
| `crates/gh/src/config.rs` or new module | **modify/create** | Local-target configuration source (GitHubAppConfig stays v1-strict, §5) |
| `crates/salsa-cli/src/main.rs` | **modify** | `--target` flag (Command::Publish :125–133), gate GitHub config/key/API on target (:2313–2343), `emit_publication_facts` (:2400) |
| `crates/gh/src/check.rs` | **modify** | Mechanical record-shape update (§8) |
| `crates/gh/src/lib.rs` | **modify** | Module map/docs if a module is added |
| `crates/gh/tests/publication.rs`, `crates/gh/tests/credential_store.rs` | **modify** | Local-target e2e, zero-mint/zero-API assertions, record round-trip |
| `infra/compose/README.md` | **modify** | Golden-path walkthrough + optional GitHub App section (§13) |
| `crates/gh/src/gitwork.rs` | **likely unmodified** | Already target-agnostic and token-optional; conditional only if pinned-SHA fetch strategy (b)/(c) of §3 is chosen |
| `crates/gh/src/credentials.rs`, `crates/gh/src/api.rs`, `crates/gh/src/scan.rs`, `crates/gh/src/admission.rs` | **will not modify** | GitHub-only code bypassed by construction; guards reused as-is |
| `config/github-app.v1.toml`, Cargo manifests, `contracts/**`, anything in `.lockedfiles` | **will not modify** | §1, §5, §12 |

## 15. Dependency-ordered follow-on sub-tickets (implementation DEFERRED)

1. **SALSA-3-08-02 — Persistence + migration**: `gh/0002` migration,
   REGISTRY entry, `PublicationRecord` reshape, reader updates
   (check.rs, main.rs report), round-trip/immutability tests.
2. **SALSA-3-08-03 — Target-neutral publisher**: extract the shared gate
   pipeline; implement the `local` delivery tail over existing gitwork
   (push + envelope output + record), resolving the pinned-SHA fetch
   strategy (§3); zero-mint/zero-API tests via FakeApi counters.
3. **SALSA-3-08-04 — CLI + configuration**: `--target` with `local`
   default per ADR-0010, local-target config source, conditional GitHub
   config/key/API loading, `emit_publication_facts` target-aware output.
4. **SALSA-3-08-05 — Documentation**: compose README golden-path
   walkthrough; GitHub App demoted to optional team-operation section.

## 16. DoD command candidates

From `crates/`: `cargo fmt --check`;
`cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test --workspace`. Targeted: `cargo test -p gh`,
`cargo test -p salsa-cli migrate`, and DB-gated e2e
`cargo test -p gh --test publication -- --ignored` (requires
`SALSA_TEST_{ADMIN,MIGRATE,WRITER}_DATABASE_URL`, publication.rs harness).

## 17. Escalations

**None.** No required change crosses `contracts/*` or any `.lockedfiles`
glob. The publication schema is internal Postgres DDL under
`crates/gh/migrations/` (unlocked); the migration registry is unlocked; all
code, test, and documentation touch-points are unlocked.
