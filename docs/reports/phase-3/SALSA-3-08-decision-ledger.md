# SALSA-3-08 decision ledger (sub-ticket 01)

Validation gate for the SALSA-3-08 builder. Every implementation-relevant
claim of `docs/reports/phase-3/SALSA-3-08-discovery.md` was re-verified
against the current tree (branch `build/salsa-3-08`, base commit
`25e0741`). All citations below are current `file:line` references.
Authority for the golden path: ADR-0010
(`docs/architecture/adr/ADR-0010-deployment-topology.md`), decision 2 —
read-only, cited, never edited.

## 1. Claim-by-claim disposition of the discovery report

| # | Discovery claim | Disposition | Current evidence |
|---|---|---|---|
| 1 | Publication pipeline lives in `gh::publish`; `publish()` is the single entry; `publish_with_token()` does the remote work | **accepted** | `crates/gh/src/publish.rs:150` (`pub async fn publish`), `:341` (`publish_with_token`) |
| 2 | Branch name is deterministic `salsa/<request-id>` | **accepted** | `crates/gh/src/publish.rs:51-53` (`publication_branch`) |
| 3 | `PublishContext` carries `request_id, config, policy, api, remote_url, pool, evidence, scanners` | **accepted** | `crates/gh/src/publish.rs:57-72` |
| 4 | Admission order: authorize → claim → durable replay → CAS verify → final op → terminal envelope → ticket digest/title → target binding → archive validation/tree digest → approvers/comment render → mint → remote work → finalize | **accepted** | `crates/gh/src/publish.rs:150-338` (steps numbered 1–11 in source) |
| 5 | Guards (`admission::evaluate`, `scan::evaluate`) run after a read-only fetch of the pinned base, before materialize/commit/push/API | **accepted** | `crates/gh/src/publish.rs:352-374` |
| 6 | Branch create-or-adopt is content-anchored on the canonical tree digest; divergent content is `Conflict`, nothing force-pushed | **accepted** | `crates/gh/src/publish.rs:377-420`; push refspec never forces: `crates/gh/src/gitwork.rs:146-163` |
| 7 | All git plumbing is token-optional (`Option<&SecretToken>`) and hermetic; tests already drive it against local paths with `None` | **accepted** | `crates/gh/src/gitwork.rs:63` (`fetch`), `:118` (`ls_remote_head`), `:146` (`push_commit`); its tests use `None` throughout |
| 8 | `push_commit` is the only operation that mutates the target; refspec `{commit}:refs/heads/{branch}` | **accepted** | `crates/gh/src/gitwork.rs:146-163` |
| 9 | Pinned-SHA fetch from a local remote requires `uploadpack.allowAnySHA1InWant` on the target | **accepted** | fixture precedent: `crates/gh/tests/publication.rs:143-152`, `crates/gh/src/gitwork.rs` test helpers |
| 10 | `PublicationRecord` has non-optional `pr_number: i64, pr_url: String, comment_id: i64` | **accepted** | `crates/gh/src/persistence.rs:61-71` |
| 11 | Schema `gh/0001_credential_audit.sql` declares the three PR columns `NOT NULL` with per-column CHECKs (`> 0`, `<> ''`); insert-only grants | **accepted** | `crates/gh/migrations/0001_credential_audit.sql:63-87` |
| 12 | `salsa migrate` REGISTRY is the only migration path; a filesystem-enumerating test forces registration of every `migrations/*.sql` | **accepted** | `crates/salsa-cli/src/migrate.rs:12-56` (REGISTRY), `:259-301` (`registry_contains_every_workspace_migration`, non-DB) |
| 13 | CLI `salsa publish <request-id> [--json]` has no target flag; remote hardcoded `https://github.com/{repository}.git` | **accepted** | `crates/salsa-cli/src/main.rs:127-133` (Command), `:2344` (remote), doc comment `:2250-2253` ("no target override") |
| 14 | `publish_command` order: uuid → `SALSA_DATABASE_URL` → chain verify → evidence fetch → policy → repo root → `GitHubAppConfig::load` → private key → `ScannerConfig::resolve` → `HttpGitHubApi` → pool → `publish()` | **accepted** | `crates/salsa-cli/src/main.rs:2253-2372` |
| 15 | Record readers: `salsa check` consistency (`check.rs`) and `emit_publication_facts`; `check.rs` never reads the `pr_*` fields | **accepted** | readers: `crates/salsa-cli/src/main.rs:2405-2431` (only non-test `pr_*` consumer); `crates/gh/src/check.rs` uses records only for digest/envelope consistency (`pr_*` appear only in its test fixture at `:328-340`) |
| 16 | No automation calls `salsa publish`; blast radius of a default change is operators and docs | **accepted** | repo-wide search: `salsa publish` appears only in docs/reports and ticket text; no workflow/script/compose caller |
| 17 | Evidence invariant: publication appends NOTHING to the evidence chain; the durable fact is the `publication_records` row | **accepted** | `crates/gh/src/publish.rs:8-11` (module doc, ticket N9.1) |
| 18 | `render_publication_comment` is a pure function over durable inputs | **accepted** | `crates/gh/src/publish.rs:632-706` (pub fn, no IO) |
| 19 | `GitHubAppConfig` fields are `version, app_id, installation_id, repository, api_base_url` | **incomplete (stale field list)** | actual: `app_client_id, installation_id, repository, api_base_url, bot_name, bot_email` + strict KNOWN-keys refusal — `crates/gh/src/config.rs:21-35`, `:73-81`. Materially relevant: `bot_name`/`bot_email` feed commit identity, and the strict config cannot carry local-target keys |
| 20 | Scanner config is mandatory (`ScannerConfig::resolve`); guards run only over changed files; empty changed set spawns no scanner process | **accepted** | `crates/gh/src/scan.rs:301-321` (`dependency_guard` no-ops with no Cargo delta); secret guard short-circuits on empty changed set; scanner-binary tests are all `#[ignore]`d (`crates/gh/tests/scanners.rs:4-12`) |
| 21 | Credential lifecycle: `mint_credential` persists audit row before token use; `finalize_credential` always runs; `CredentialLedger::audit_rows` is the zero-mint proof seam | **accepted** | `crates/gh/src/publish.rs:287-338`; `crates/gh/src/persistence.rs` (`audit_rows`) |

No claim was contradicted or unverifiable. Line counts of every key file
match the discovery snapshot exactly (no drift): publish.rs 736,
gitwork.rs 487, config.rs 337, persistence.rs 358, check.rs 366,
main.rs 5948, migrate.rs 446, tests/publication.rs 1024.

## 2. Entry-point decision (smallest additive path)

`publish()` (`crates/gh/src/publish.rs:150`) remains the single
publication entry for both targets. `PublishContext` is restructured:
the GitHub-only fields `config`, `api`, `remote_url` are replaced by one
enum field:

```rust
pub enum PublishTarget<'a> {
    Local { repository: &'a std::path::Path },
    GitHub { config: &'a GitHubAppConfig, api: &'a dyn GitHubApi, remote_url: &'a str },
}
```

This makes "zero GitHub API, zero credentials on the local path"
**structural**: the `Local` variant cannot carry an API handle or App
config. Sole caller to update: `publish_command`
(`crates/salsa-cli/src/main.rs:2359`) plus the `gh` integration-test
harness (`crates/gh/tests/publication.rs`). No other constructor of
`PublishContext` exists (repo-wide search).

## 3. Target-selection contract (conclusive)

- **CLI syntax:** `salsa publish <request-id> [--target <local|github>] [--json]`
  via a clap `ValueEnum` (`local`, `github`). Unknown values are rejected
  by clap deterministically.
- **Default:** `local` (ADR-0010 decision 2: local is the golden path;
  GitHub is opt-in). Compatibility: claim 16 — no in-repo automation
  invokes `salsa publish`, so flipping the default affects only operators
  and documentation, both updated in this commit.
- **Local repository path source:** environment variable
  `SALSA_LOCAL_PUBLISH_REPO` (absolute or relative path to a bare repo or
  working clone). A machine-specific filesystem path does not belong in
  the committed, strictly-validated `github-app.toml`
  (`crates/gh/src/config.rs:73-81` refuses unknown keys), and adding keys
  there would entangle the credential-free path with GitHub App config.
  Env-var config matches the existing `SALSA_DATABASE_URL` convention.
- **Precedence table:**

  | Source | Value | Result |
  |---|---|---|
  | flag absent | — | `local` |
  | `--target local` | — | `local` |
  | `--target github` | — | `github` |
  | config file | n/a | no config-file target source exists → conflicts impossible by construction |

- **Validation order (local):** `SALSA_LOCAL_PUBLISH_REPO` must be set,
  and must name an existing directory, checked in `publish_command`
  **before** any GitHub config/key/API loading and before any git
  action. Errors are deterministic and actionable.
- **GitHub compatibility:** `--target github` preserves today's exact
  prerequisite chain (config → private key → `HttpGitHubApi` → hardcoded
  `https://github.com/{repository}.git`) and output.

## 4. Local isolated-workspace mechanism (bare + working clones)

All assembly happens in a `tempfile::tempdir()` workspace
(`crates/gh/src/publish.rs:352-355`); the target repository is touched
only through `fetch`/`ls-remote`/`push` as a *remote*
(`crates/gh/src/gitwork.rs`), never through its worktree, index, or
`HEAD`. `push_commit` pushes refspec `{commit}:refs/heads/{branch}`
(`gitwork.rs:146-163`) — it creates exactly one new ref and can never
force-update, delete, or check out anything. This mechanism is already
proven against local path remotes by the existing gitwork and
publication tests, and works identically for bare repositories and
working clones (pushing to a non-checked-out branch of a working clone
is an ordinary ref creation).

**Caveat (documented, required):** the pinned-base fetch targets a SHA,
so the local target must advertise
`uploadpack.allowAnySHA1InWant=true` (fixture precedent
`crates/gh/tests/publication.rs:143-152`). The golden-path docs state
this; the fetch failure already maps to an actionable
`Admission("pinned base ... could not be fetched ...")` error
(`publish.rs:356-361`).

## 5. Shared-admission extraction point

Steps 1–10 of `publish()` (authorize through comment render,
`publish.rs:150-285`) are target-independent and stay exactly where they
are — they already run once before any target dispatch. The git phase
currently inlined in `publish_with_token` (`publish.rs:352-420`:
tempdir, pinned-base fetch, `admission::evaluate`, `scan::evaluate`,
content-anchored create-or-adopt, materialize/commit/push) is extracted
into one target-agnostic function:

```rust
pub fn admit_and_push_branch(
    request_id, remote_url, token: Option<&SecretToken>, pinned_base,
    tree, tree_digest, claimed_digest, bot_name, bot_email, scanners,
) -> Result<BranchOutcome, PublishError>  // { head_sha, pushed }
```

- GitHub tail: mint → `admit_and_push_branch(.., Some(token), ..)` →
  PR/comment create-or-adopt → record insert → finalize (unchanged
  semantics, same error categories).
- Local tail: `admit_and_push_branch(.., None, ..)` → record insert.
- Guards therefore execute exactly once per invocation, before any
  target mutation, with zero duplicated admission logic, and the local
  path consumes the same `ValidatedTree` produced by step 9
  (`validate_archive` + `canonical_tree_digest`, `publish.rs:274-277`) —
  no unverified-filesystem-tree bypass exists because `publish()` is the
  only production caller and derives the tree from the CAS-verified
  archive.
- One target-binding nuance: step 8's repository-name check
  (`publish.rs:262-272`) compares the envelope's sole target binding
  against `config.repository` — meaningful only for GitHub and kept on
  that arm. For local targets the binding still supplies the
  `pinned_ref`; ancestry/containment is enforced by fetching that pinned
  base **from the local target itself** (a target that does not contain
  the pinned base fails closed).

**Commit identity (local):** `bot_name`/`bot_email` live in
`GitHubAppConfig`, which the local path must not require. Decision:
fixed factory identity constants `salsa-factory` /
`salsa-factory@localhost` in `publish.rs`. Commit authorship is
cosmetic provenance; the verifiable anchor remains the result-tree
digest in the commit message (`publish.rs:407-410`).

## 6. Credential/API isolation seam

- Structural: `PublishTarget::Local` has no `api` and no `config` field;
  the mint/finalize window (`publish.rs:287-338`) moves entirely inside
  the GitHub arm. The local arm cannot reach `mint_credential`.
- Proof seams (both already exist): `CredentialLedger::audit_rows()`
  (`persistence.rs`) must stay empty after a local publication
  (mint rows persist before any token use, so zero rows ⇔ zero
  lifecycle events); the `FakeApi` double in
  `crates/gh/tests/publication.rs` counts `mint_calls`/`revoke_calls`
  for GitHub-arm regression.

## 7. Durable local-target identity (non-frozen) and record consumers

`crates/gh/migrations/*.sql` and `publication_records` are **not**
locked (verified against `.lockedfiles`: locks cover
`contracts/schemas/**`, `docs/policies/**`, ADRs, phase-1 tickets,
workflows, `infra/plane-b/**`, `.gitignore`, `AGENTS.md`). New
migration `gh/0002_publication_target.sql`, applied only via `salsa
migrate` (REGISTRY entry added; registration enforced by the
fs-enumerating test `migrate.rs:259`):

- `ADD COLUMN target TEXT NOT NULL DEFAULT 'github'` with
  `CHECK (target IN ('github','local'))` — the default back-fills the
  existing GitHub rows truthfully.
- `pr_number`, `pr_url`, `comment_id` → `DROP NOT NULL` (their existing
  per-column CHECKs pass `NULL`).
- Named table CHECK tying shape to target: `github` ⇒ all three PR
  columns `NOT NULL`; `local` ⇒ all three `NULL`.

Rust side: `PublicationTarget { Github, Local }` enum (TEXT-mapped) on
`PublicationRecord`; `pr_number/pr_url/comment_id` become `Option<_>`.
Consumers updated: `persistence.rs` (columns/insert/row mapping),
`check.rs` (test fixture only — the consistency logic never reads
`pr_*`), `main.rs` `emit_publication_facts` (target-aware),
`tests/publication.rs` + `tests/credential_store.rs` fixtures.

**Replay semantics:** replay stays digest-anchored exactly as today
(`publish.rs:206-222`): a request already published (to either target)
with the same digest returns its durable record — including its
original target — regardless of the `--target` flag of the re-run; a
different digest remains `Conflict`. One publication per request, ever.

## 8. Evidence delivery and push/evidence/record ordering

- The evidence body is rendered by the existing pure
  `render_publication_comment` (`publish.rs:632`), unchanged, at step 10
  — i.e. **before** push and before record insert, preserving the
  validated ordering (render → push → record). For local targets the
  rendered body is returned in `PublicationFacts` as
  `envelope_markdown: Option<String>` (`Some` on fresh success, `None`
  on GitHub target and on durable replay), and the CLI writes it to
  `salsa-publication-<request-id>.md` in the operator's working
  directory, printing the path.
- Recovery semantics preserved: push-then-record (as today,
  `publish.rs:514-530`). A crash between push and record insert is
  healed by the content-anchored adopt arm on re-run (identical content
  adopts the pushed branch, then records); recorded-without-push cannot
  occur. The replay path re-prints facts from the durable record; the
  envelope file is re-derivable (same pure render over durable inputs)
  but not re-written on replay — stated in operator output.
- Evidence-chain invariant kept: publication appends nothing to the
  chain (claim 17); the file is an operator convenience copy of the
  same body GitHub targets receive as a PR comment.

## 9. Operator review/merge instructions (source-validated)

Local success output prints, with actual resolved values:

- Inside the target repository: `git diff main...salsa/<request-id>`
- From a separate clone:
  `git fetch <repo-path> salsa/<request-id> && git diff main...FETCH_HEAD`
- Merge via the operator's normal workflow (e.g.
  `git merge --no-ff salsa/<request-id>`); SALSA never merges
  (ADR-0010: no automatic merge).

The fetch-qualified variant is required because a separate clone does
not see the target's refs without a fetch; `FETCH_HEAD` avoids
inventing remote-tracking configuration.

## 10. Test inventory and DoD

Constraint honored: the compose stack and `infra/compose/.env` exist
only in the main checkout; **no live DB-backed tests run in this
worktree** (incident E3-06 hygiene). DB-gated tests are written
`#[ignore]`d (existing `SALSA_TEST_*_DATABASE_URL` pattern,
`tests/publication.rs:1-40`) and deferred to the next dogfood run.
Scanner binaries (gitleaks/cargo-deny) are likewise absent here; all
un-gated new tests use trees whose changed set is empty or that fail in
`admission::evaluate` first, so no scanner process is ever spawned
(claim 20).

New un-gated tests (run in DoD):
1. `admit_and_push_branch` vs a **bare** target: ref snapshot before;
   first publish creates only `salsa/<id>` (pushed=true); all
   pre-existing refs byte-identical.
2. Same vs a **working clone**: HEAD, index/status, and worktree bytes
   snapshot unchanged; only the new ref appears.
3. Same-content re-run adopts (pushed=false, same head, no ref update).
4. Divergent pre-existing `salsa/<id>` → `PublishError::Conflict`, ref
   unchanged.
5. SALSA-3-05 undeclared-deletion fixture → `PublishError::Admission`,
   complete ref set unchanged, no branch created.
6. `PublicationTarget` serialization round-trip (unit).
7. `migrate.rs` registry test picks up `gh/0002` automatically (existing
   non-DB test).

New `#[ignore]`d DB-gated tests (next dogfood): full local `publish()`
e2e — record `target='local'`, `pr_*` all `NULL`, zero
`audit_rows`, envelope markdown present, replay adoption; plus updated
GitHub-path regressions (mechanical context-shape updates only).

DoD from `crates/`: `cargo fmt --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace`.

## 11. Locked-path impact matrix

| Touched path | Locked? |
|---|---|
| `crates/gh/src/{publish,persistence,check}.rs` | no |
| `crates/gh/migrations/0002_publication_target.sql` (new) | no |
| `crates/gh/tests/{publication,credential_store,local_publication}.rs` | no |
| `crates/salsa-cli/src/{main,migrate}.rs` | no |
| `infra/compose/README.md` | no (`infra/plane-b/**` is locked; compose is not) |
| `docs/reports/phase-3/*` (this ledger, exit note) | no |

**Locked-path impact: none.** No `Cargo.toml`/`Cargo.lock` change, no
new dependency, no frozen contract/schema change, no ADR edit. No T3
escalation required.

## 12. Builder authorization

All twelve SALSA-3-08-01 acceptance criteria are satisfied by this
ledger. The builder sequence 02 → 03 → 04 → 05 → 06 is authorized with
no unresolved implementation choices.
