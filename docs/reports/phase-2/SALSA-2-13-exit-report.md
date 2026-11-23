# SALSA-2-13 exit report — GitHub App identity, draft PR, evidence envelope as PR comment

Builder: autonomous build agent, worktree `build/salsa-2-13`.
Ticket: `docs/tickets/phase-2/SALSA-2-13-github-app-draft-pr.md` with
binding amendments N8 (verified surfaces), N9 (owner rulings), N10
(revocation-failure representation, Option B), N10a (credential-defect
disposition contract). Plan: `.tmp/plan-FINAL-APPROVED.md` (seq 60).

## 1. What was built, per normative requirement

- **N1 — committed non-secret config.** `config/github-app.v1.toml`
  (new) carries `app_client_id`, `installation_id`, `repository`,
  `api_base_url`, `bot_name`, `bot_email` with clearly marked
  placeholder values (`installation_id = 0`). `gh::config` loads it
  fail-closed: placeholder/empty/zero values, non-`https` API base, and
  malformed `owner/repo` are load errors. The private key never lives in
  the repository: `read_private_key_pem` resolves
  `SALSA_GITHUB_APP_PRIVATE_KEY_PATH` (or the documented default
  outside the worktree), refuses paths inside the repository root, and
  refuses world-readable files. Unit-tested in `gh::config`.
- **N2 — credential service.** `gh::credentials` + `gh::api`
  (`HttpGitHubApi`): RS256 App JWT (iat backdated 60 s, 540 s lifetime —
  compile-time const assertion keeps it under GitHub's 600 s cap), POST
  `/app/installations/{id}/access_tokens` downscoped to
  `repositories=[repo]`, `permissions={contents:write,
  pull_requests:write}`; DELETE `/installation/token` for revocation.
  Tokens live only in `SecretToken` (no `Debug`/`Display` leak, zeroized
  reveal discipline); every error path redacts token bytes
  (`[REDACTED-TOKEN]`, loopback-tested). Reads retry once; mutations
  (mint/revoke/create) never retry.
- **N3 — credential audit + checker.**
  `crates/gh/migrations/0001_credential_audit.sql` (registered in
  `salsa-cli::migrate` REGISTRY) creates `credential_mints`,
  `credential_outcomes` (XOR of `revoked_at`/`revocation_exception`,
  typed prefix enforced by CHECK), `credential_dispositions`,
  `publication_records`, and the `credential_audit` view; writer role is
  insert+select only (UPDATE/DELETE denied, DB-tested).
  `gh::check::credentials_report` enforces mint↔outcome pairing over the
  mint rows themselves: unrevoked-past-expiry+grace (300 s) and typed
  exceptions are **issues** until an N10a disposition row exists, then
  informational; publication records must bind to the claimed digest and
  a terminal envelope. Wired into both `salsa check consistency` legs
  (planning and execution) as the `credentials` section — text + JSON,
  non-zero exit on defects.
- **N4 — identity grant.** `config/identity.v1.toml`: new `publisher`
  role (`open-pr`), held by `service/orchestration` (now
  `["service", "publisher"]`); all agent principals are denied `open-pr`
  (ratified-grants test extended in `crates/identity`). `gh::publish`
  requires `Action::OpenPr` **before any store read or network/remote
  side effect** (tested with a dead DB URL + unreachable remote: zero
  API calls).
- **N5 — publication step.** `gh::publish::publish`: admission from the
  durable `request:result-tree:v1` claim → CAS fetch + re-digest →
  digest-anchored final-operation lookup
  (`completed_operation_for_output_digest`, additive query in
  `orchestration::execution::persistence`; zero or multiple matches fail
  closed) → terminal declared-v2 execute envelope (Accepted, matching
  result-tree, passing test stage) → sole `admission.ticket_digest`
  measure → ticket title grammar (`# <ID>: <title>`) → target/repo
  binding → strict ustar archive validation + canonical tree digest →
  every consumption's approval row must resolve. Then: branch
  `salsa/<request-id>` (adopt-by-canonical-tree-digest or materialize +
  commit with config-pinned bot author/committer + push), draft PR
  (adopt sole open PR when head matches, else create `draft:true` on the
  pinned base), evidence-envelope comment (marker-keyed adopt, author
  must be the bot, body carries the claimed digest; rendered via
  `render_publication_comment` — stage table, approvals, digests,
  verify-chain instructions; **never** an evidence-chain append, N9.1)
  → `publication_records` row (insert-once; divergent digest = Conflict
  before any mint) → deterministic revocation. N10: a revocation failure
  persists the typed `github-credential-revocation-failure: ` exception
  on the audit row, surfaces `PublishError::RevocationFailure` with the
  completed publication facts, and the CLI (`salsa publish`) prints the
  facts **and still exits non-success**. The defect stays a
  `credentials` consistency issue until `salsa gh resolve-credential`
  (N10a: `resolve-escalation` grant required, non-blank note, one
  disposition per mint, active-defect precondition) records
  accountability.
- **N6 — testability without live GitHub.** `GitHubApi` is a trait;
  `HttpGitHubApi` is exercised against a loopback scripted HTTP server
  (7 tests: JWT shape/signature, downscoped mint body, revoke semantics,
  retry discipline, redaction); the publication pipeline is exercised
  end-to-end against a disposable PostgreSQL + a local bare Git remote +
  a scripted fake API (7 DB-gated tests).
- **N7 — scope discipline.** No auto-merge, rulesets, webhooks, check
  runs, or frozen-schema/locked-file changes. No new external packages
  beyond the ticket's permitted `jsonwebtoken` 10.4 (see judgment call
  1).

New crate `crates/gh` (≈5.4 k lines incl. tests): `config`, `api`,
`credentials`, `persistence`, `archive`, `gitwork`, `publish`, `check`.
CLI additions: `salsa publish <request-id> [--json]`, `salsa gh
resolve-credential <mint-row-id> --resolver <principal> --note <text>`,
and the `credentials` section in `salsa check consistency`.

## 2. Acceptance criteria

| AC | Status | Evidence |
|----|--------|----------|
| 1. Config exists, no secrets, fail-closed load; key-path rules unit-tested | **Met** | `config/github-app.v1.toml` (placeholders only); `gh::config` unit tests: placeholder refusal, https-only, repo-interior/world-readable key refusal |
| 2. Downscoped mint + deterministic revoke; tokens never on disk/logs/errors/evidence/audit (tested); revocation failure → typed exception + loud non-success + consistency defect until disposition | **Met** | `http_api.rs` (exact downscoped body, redaction, no-retry mutations); `publication.rs::a_revocation_failure_is_a_security_event_until_dispositioned` (facts present, exit path non-success, issue → informational after disposition); audit rows carry no token column at all |
| 3. Migration registered; `credentials` section enforces mint↔outcome pairing over mint rows | **Met** | `migrate.rs` REGISTRY entry; `credential_store.rs` (cardinality, XOR, prefix, immutability); `check.rs` unit tests + `salsa-cli` execution-consistency DB test runs the section live |
| 4. `publisher` role granted open-pr, held by `service/orchestration`; refusal before any GitHub call | **Met** | `config/identity.v1.toml`; `identity` ratified-grants test; `publication.rs::authorization_is_refused_before_any_store_or_remote_io` (zero API calls, dead DB) |
| 5. Digest-verified admission, branch + draft PR + rendered envelope comment + durable record (N9.1), fail-closed errors, digest-keyed idempotency — mock-tested | **Met** | `publication.rs`: happy path (branch parent = pinned base, bot identity, draft PR, marker comment, record, clean revocation), replay (zero mints), record-digest conflict (refuses pre-mint), identical-content branch adoption, different-content Conflict (branch untouched, no PR/record), observation binding |
| 6. Live smoke exists, `--ignored` + `SALSA_GITHUB_LIVE=1`-gated, skips cleanly ungated | **Met (execution deferred to operator)** | `crates/gh/tests/live_smoke.rs`: mint → read works → revoke → read rejected 401; early-returns with a skip notice when ungated (verified in the ignored run) |
| 7. DoD green; contracts suite untouched and green; no locked file; no model-name literal outside config/; this report | **Met** | Section 3 outputs; `git status` touches no `.lockedfiles` glob; literal grep over the full diff and new crate: no matches |

## 3. Definition-of-done outputs (verbatim)

From `crates/`:

```text
$ cargo fmt --check
(exit 0, no output)

$ cargo clippy --workspace --all-targets -- -D warnings
(exit 0, no warnings)

$ cargo test --workspace
60 test binaries; aggregate:
passed=388 failed=0 ignored=64
(baseline before this ticket: 351 passed / 0 failed; +37 from crates/gh,
identity, and the salsa-cli/orchestration additions)
  gh (lib):              30 passed
  gh tests/http_api:      7 passed
  gh tests/publication:   1 passed (authz; 7 DB-gated ignored)
  identity (lib):        11 passed
```

From `contracts/tests` (`npm test`, after `npm ci`):

```text
71 passed, 0 failed
71 passed, 0 failed
48 passed, 0 failed
5 passed, 0 failed
```

Identical to the dispatch baseline 71/71/48/5 — no contracts file was
touched.

## 4. DB-gated outputs (verbatim, disposable-DB recipe)

```text
$ cargo test -p gh -- --ignored
tests/credential_store.rs:  test result: ok. 5 passed; 0 failed
tests/live_smoke.rs:        test result: ok. 1 passed (skip notice; ungated)
tests/publication.rs:       test result: ok. 7 passed; 0 failed

$ cargo test -p orchestration --test execution_state -- --ignored
test result: ok. 6 passed; 0 failed   (includes the new
  the_final_operation_lookup_is_digest_anchored_and_unique)
$ cargo test -p orchestration --test consumption -- --ignored
test result: ok. 5 passed; 0 failed
$ cargo test -p approvals --test postgres -- --ignored
test result: ok. 7 passed; 0 failed
$ cargo test -p consistency --test three_way_binding -- --ignored
test result: ok. 1 passed; 0 failed
$ cargo test -p artifact-store --test postgres -- --ignored
test result: ok. 1 passed; 0 failed
$ cargo test -p evidence --test consumption -- --ignored
test result: ok. 1 passed; 0 failed
$ cargo test -p evidence --test disposition -- --ignored
test result: ok. 1 passed; 0 failed
$ cargo test -p salsa-cli -- --ignored
test result: ok. 10 passed; 0 failed
```

Out-of-recipe, pre-existing, unrelated to this ticket (recorded for
transparency; both fail only on absent environment, not on behavior):

- `orchestration tests/live_restate.rs` — requires downloading/launching
  Restate 1.8.1; not in the dispatch's suite list; this ticket does not
  touch the engine.
- `evidence tests/{grants,postgres,postgres_v1}.rs` and `consistency
  tests/consistency.rs` (real-workflow) — legacy SF-1-04 suites keyed to
  `FACTORY_MIGRATE/WRITER_DATABASE_URL`, a different recipe than the
  `SALSA_TEST_*` disposable one; they `DROP TABLE … CASCADE` in the
  targeted database, so pointing them at the live compose stack is an
  operator decision, not a builder one. Their failure mode here is
  "environment variable NotPresent", not behavior.

## 5. Judgment calls

1. **`jsonwebtoken` crypto backend.** The permitted `jsonwebtoken` 10.4
   ships no default signing backend; RS256 requires choosing its
   `rust_crypto` feature (pure Rust: `rsa`, `p256`, `p384`,
   `ed25519-dalek`, …, all new lock entries are transitive deps of that
   feature). The alternative `aws_lc_rs` needs C/cmake builds. No new
   *direct* dependency was added.
2. **Embedded TEST-ONLY RSA keypair.** `.gitignore` (locked) excludes
   `*.pem`, so the loopback JWT tests embed a freshly generated,
   clearly-labeled TEST-ONLY keypair as string constants in
   `tests/http_api.rs`. It is registered nowhere and grants nothing.
3. **Committed config fails closed via placeholders.** Per the
   pre-answered plan question, `config/github-app.v1.toml` is committed
   with placeholder values; `installation_id = 0` and the placeholder
   client id refuse to load, so nothing can accidentally use it before
   the operator registers the App.
4. **Repository ↔ target binding.** The envelope's sole target ref
   (`owner/repo@sha`) must name the configured repository; publication
   refuses cross-repo publication rather than trusting config alone.
5. **PR title grammar.** The admitted ticket's first line must be
   exactly `# <ID>: <title>` (the N7a member grammar); the PR title is
   `<ID>: <title>`. Malformed boundaries refuse rather than guess.
6. **`credentials` section on both consistency legs.** N3 says `salsa
   check consistency`; the CLI has planning and execution legs, so the
   section runs (and gates exit codes) on both, including the degraded
   planning path.
7. **Evidence chain verified at the CLI boundary.** `salsa publish`
   refuses on a broken chain before calling `publish()`; the library
   consumes already-verified envelope bytes.
8. **Revocation-failure exit semantics (N10).** When publication
   succeeded but revocation failed, `salsa publish` prints the durable
   facts *and* exits non-success; the typed exception lives only on the
   audit row — never in the evidence chain (N9.1/N10 boundary).
9. **Test-harness workaround for sandboxed bare repos.** The build
   sandbox injects `safe.bareRepository=explicit`; test helpers address
   bare remotes via `git --git-dir=…` instead of `-C`. Production code
   is unaffected (it only fetches/pushes to the remote URL).
10. **salsa-cli DB test harness migration list.** The existing
    execution-consistency CLI test's disposable DB now also applies
    `gh/0001_credential_audit.sql`, mirroring the real REGISTRY, because
    the execution leg now reads the credential tables.

## 6. Live smoke — deferred to operator

The operator has not yet registered the GitHub App, so ADR-0004
conformance check 1 was **not** executed live (per the dispatch's
explicit instruction). The executable form is committed:

```sh
SALSA_GITHUB_LIVE=1 \
SALSA_GITHUB_APP_PRIVATE_KEY_PATH=/secure/location/fab.pem \
cargo test -p gh --test live_smoke -- --ignored --nocapture
```

It mints one real downscoped token, proves it reads, revokes it, and
asserts the platform rejects it afterwards (401).

## 7. Escalations

None. No frozen contract or locked file conflicted with the plan.

## 8. Commit discipline

Single commit, subject `SALSA-2-13: GitHub App identity, draft PR,
evidence envelope as PR comment`, no trailers; `.tmp/` and `research/`
not staged; no `.lockedfiles` path modified; no model-name literal
outside `config/` (the only model strings in tests are the established
`fake-provider`/`fake-model` fixtures).
