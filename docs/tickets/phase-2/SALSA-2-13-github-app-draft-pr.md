# SALSA-2-13: GitHub App identity, draft PR, evidence envelope as PR comment

**Sprint:** 2 · **Priority:** P0 · **Effort:** M–L · **Status:** MERGED — commit d05e0ea (plan approved seq 60, request 01a20639-922f-75c1-84c1-421aa0c543e7); live GitHub smoke deferred to operator (App registration pending); exit report `docs/reports/phase-2/SALSA-2-13-exit-report.md`
**Dispatch mode:** factory planning run (not direct).

## 1. Overview

ADR-0004 commits the factory to a machine principal on GitHub: a GitHub
App ("FAB") whose bot identity authors every factory-made branch, commit,
and pull request — never the operator's user credentials. The Phase 2
exit criterion (SCOPE.md §Exit criterion) requires a successful execution
run to end in a **draft PR opened by that App identity with the evidence
envelope rendered as a PR comment**, the whole chain verifiable by
`salsa verify-chain`.

This ticket builds that publication leg: the credential service (mint →
use → revoke, with audit rows and a fail-loud revocation-failure path),
the identity grant that authorizes it, and the draft-PR step that
publishes a verified result tree produced by the SALSA-2-11 execution
workflow.

## 2. Technical

### Verified facts (sources read 2026-11-22)

- `crates/gh` is a placeholder (16 lines, `smoke_check` only) — this
  ticket fills it.
- `config/identity.v1.toml` declares the closed action vocabulary
  including `open-pr`, currently granted to **no role** ("deliberately
  granted to no role until SALSA-2-13 owns PR identity"). Principals
  carry a `roles = [...]` array, so a principal can hold multiple roles.
- `crates/identity` exposes `Action::OpenPr` and fail-closed
  `IdentityPolicy::require(principal, action)` (SALSA-2-06, merged).
- The approved SALSA-2-11 plan (seq 54) terminates a successful
  execution with: the canonical result tree as **Git archive bytes
  CAS-stored** under the claim `request:result-tree:v1`, a passing-test
  `StageRecord`, and a terminal basis — three bindings of one digest.
  This ticket consumes that digest; it never recomputes or trusts a
  caller-supplied tree.
- ADR-0004 platform facts: installation tokens have a fixed ~1 h TTL and
  accept no shorter-TTL mint parameter; `max_credential_ttl_seconds` is a
  factory-enforced bound realized by active revocation
  (`DELETE /installation/token`); a failed revocation is a security
  event and a typed policy exception in evidence, never silent. Mint and
  revocation actuals are audit rows. Two conformance checks: (1) mint →
  revoke → platform rejects the token; (2) every mint audit row has a
  matching revocation row or a recorded exception, quantified over the
  mint rows themselves.
- `jsonwebtoken` v10.4.0 is already in `crates/Cargo.lock` (transitive
  via restate-sdk); `reqwest` 0.12 (rustls) is already a direct
  dependency of three workspace crates. GitHub App auth = RS256 app JWT
  (iss = app client id, exp ≤ 10 min) exchanged at
  `POST /app/installations/{installation_id}/access_tokens`, with
  `repositories` and `permissions` downscoping in the request body.
- House HTTP-test pattern: loopback scripted mock server over
  `tokio::net::TcpListener` (`crates/model-gateway/tests/facade.rs`) —
  no mock-server dependency needed.
- Migration-registry precedent (SALSA-2-19, N7/E-02): a crate owns its
  migration file; `salsa-cli`'s REGISTRY is the single ordered list.

### Normative requirements

**N1 — `config/github-app.v1.toml` (no secrets).** Explicit
`version = 1`. Declares: `app_client_id`, `installation_id`,
`repository` (exact `owner/repo` key the installation is scoped to), and
`api_base_url` (literal `https://api.github.com` in the committed file;
overridable only by editing this reviewed config — no env override).
Loaded fail-closed by `crates/gh` with the same discipline as
`identity.v1.toml`: unknown version, missing field, malformed repo key,
or non-https base URL refuses the whole config. The App **private key is
never in this file or the repo**: its filesystem path comes from
`SALSA_GITHUB_APP_PRIVATE_KEY_PATH`; the loader refuses a path that
resolves inside the repository worktree and refuses a world-readable
file. No fallbacks, no parent-directory scans.

**N2 — Credential service in `crates/gh`.** `mint()` builds the RS256
app JWT and exchanges it for an installation token downscoped in the
mint request to the single configured repository with permissions
exactly `{contents: write, pull_requests: write}`; `revoke()` calls
`DELETE /installation/token`. Tokens live only in process memory; they
are never written to disk, evidence, audit rows, or logs, and are
redacted from error values (unit-tested). Every mint is paired with a
revoke at publication-step completion (success or failure) or at the
factory authority bound, whichever comes first. A failed revocation is
(a) a typed exception recorded on the mint's credential-audit row and
(b) a security event the publication step reports loudly (non-success
process outcome; the `credentials` consistency section reports a defect
until operator disposition) — representation per N10.

**N3 — Credential audit rows + conformance check.** `crates/gh` owns
`crates/gh/migrations/0001_credential_audit.sql` creating
`credential_audit` (id, request linkage, installation id, repository,
granted permissions, minted_at, revoked_at nullable, revocation
exception nullable — never the token itself), registered in the
`salsa-cli` migration REGISTRY after the existing entries. `salsa check
consistency` gains a `credentials` section implementing ADR-0004's
quantified check: every mint row has a matching revocation row or a
recorded exception; any other state is a finding. An unloadable
`github-app.v1.toml` is **not** a credentials finding when no mint rows
exist (a factory that has never minted is clean); mint rows with no
loadable config fail closed.

**N4 — Identity grant.** Add role `publisher` with actions
`["open-pr"]` to `config/identity.v1.toml` and add `publisher` to
`service/orchestration`'s roles (least privilege: no change to the
`service` role shared grammar; no new principal — the GitHub App bot is
the *credential* the orchestration service wields, not a factory
principal; GitHub-side authorship is recorded in the PR itself and the
audit rows). The publication step requires
`policy.require("service/orchestration", Action::OpenPr)` fail-closed
**before any GitHub call**; a denial mints nothing, calls nothing,
writes nothing.

**N5 — Draft-PR publication step.** A publication function (invoked by
the SALSA-2-11 execution workflow after its terminal PASS; wire-up may
land behind an explicit verb if 2-11's terminal hook is not yet
callable — see N7): (1) admission — fetch the `request:result-tree:v1`
claim for the request, fetch the Git-archive bytes from CAS, verify the
digest byte-for-byte before use; (2) materialize the archive in a fresh
temp workspace, create branch `salsa/<request-id>` from the pinned base
ref recorded in the execution evidence, commit the tree authored by the
App bot identity, push with the minted token; (3) open a **draft** PR
titled from the ticket, body carrying the result-tree digest and request
id; (4) render the request's evidence envelope as a single PR comment —
human-readable chain summary: per-stage records (stage, actor, verdict,
artifact digests), the approval (approver, seq, digest), the result-tree
digest, and the exact `salsa verify-chain` / `salsa evidence <id>
--verify` commands; (5) insert a durable publication record row (see
N9.1) recording PR number, PR URL, comment id, branch, head commit SHA,
and the result-tree digest. Every GitHub failure is
fail-closed: no partial success is recorded as success; branch-exists
and PR-exists conflicts resolve idempotently by digest comparison
(same digest ⇒ adopt the existing branch/PR and continue; different
digest ⇒ escalate).

**N6 — Testability without live GitHub.** The GitHub HTTP surface sits
behind a trait; unit and integration tests use the house loopback
scripted-mock pattern covering: JWT claims shape; downscoped mint body;
token redaction; revoke-on-success, revoke-on-failure, and
revocation-failure → typed exception + audit row; publication happy
path; digest-mismatch admission refusal; idempotent branch/PR conflict
handling; identity denial writes nothing. Live validation is a separate
`--ignored` smoke test gated on `SALSA_GITHUB_LIVE=1` plus the operator
preconditions below; it must mint, revoke, and assert the platform
rejects the revoked token (ADR-0004 conformance check 1).

**N7 — Scope discipline.** No auto-merge, no ruleset/branch-protection
configuration, no PR review automation, no check-runs API, no webhook
receiver, no multi-repo support. If the merged SALSA-2-11 terminal
surface does not yet expose a hook to invoke publication in-workflow,
expose the step as `salsa publish <request-id>` (same admission path)
and record the gap in the exit report rather than modifying 2-11's
workflow beyond an additive call site.

**N8 — Verified integration surfaces (amendment 1, 2026-11-22; binding
resolutions to the seq-55 planning escalation).** The planning run held
because the declared context omitted the merged SALSA-2-11 surfaces. The
facts below were verified by the architect against main (post-2-11 merge,
`3a3634d`) and are binding; the plan builds on them without re-deriving
them from unavailable source.

1. **Execution terminal + result-tree retrieval.** The request-final
   claim key literal is `request:result-tree:v1`
   (`orchestration::execution::machine::RESULT_TREE_CLAIM_KEY`, mirrored
   as `consistency::execution::RESULT_TREE_CLAIM_KEY`). Claims live in
   `execution_claims` (owned by
   `crates/orchestration/migrations/0001_execution_state.sql`, already in
   the migrate REGISTRY), written atomically with stage completion by
   `orchestration::execution::persistence`; the writer role has no
   UPDATE/DELETE on the table. Publication admission reads the claim row
   for the request, then resolves the digest through CAS.
2. **CAS retrieval + digest verification.**
   `artifact_store::ArtifactStore::{put, get, exists}` and
   `artifact_store::digest(bytes) -> String` (canonical
   `sha256:<64 hex>`). `get` returns stored bytes; the caller re-verifies
   the digest over the returned bytes before use (the digest-verified
   resolve pattern in `crates/consistency/src/execution.rs`).
3. **Evidence append + read.** `evidence::EvidenceStore::{append,
   append_idempotent}` append validated envelope bytes;
   `evidence::get_by_request_id` reads a request's records ordered by
   seq; env-URL helpers `get_by_request_id_database_url` /
   `append_database_url` exist. Publication reads the chain via
   `get_by_request_id` to render the PR comment; it appends nothing to
   the chain (N9.1).
4. **Typed revocation-failure exception — no schema change.**
   Superseded in part by N10: the exception is recorded on the mint's
   credential-audit row (typed kind + detail with the exact prefix
   `github-credential-revocation-failure: `), NOT in the sealed request
   envelope. Mutual exclusivity of post-revocation outcomes: success =
   audit row `revoked_at` set and no exception recorded; failure =
   audit row exception set AND a non-success process outcome. Never
   both; the `credentials` checker section enforces the pairing.
5. **Consistency reporting + CLI dispatch.** The new `credentials`
   section follows the SALSA-2-06 `crates/salsa-cli/src/identity_check.rs`
   pattern (plain-data report assembled fail-closed, surfaced on clean
   and degraded paths); the execution precedent dispatches via a
   dedicated command function (`execution_consistency_command`) called
   from `salsa check consistency` in `crates/salsa-cli/src/main.rs`
   (clap derive subcommands; `fn main` at the top level dispatches).
   `main.rs` (~216 KiB) is deliberately NOT in the declared planning
   context; these dispatch facts are binding and sufficient — the plan
   adds a new subcommand variant plus a command function, mirroring the
   execution-consistency wiring.
6. **Safe Git credential delivery.** `stage_runner::gitops` exposes the
   house `git` invocation helpers (incl. `export_archive`). Binding
   mechanism for authenticated push: the installation token is delivered
   ONLY via a process-private environment variable consumed by an
   ephemeral inline credential helper configured per invocation
   (`-c credential.helper=` inline shell that echoes
   `username=x-access-token` / `password=$<var>`); the `-c` literal
   contains no secret, the token never enters the remote URL,
   `.git/config`, any file on disk, or the command line. Publication may
   add its own helper functions beside `gitops` rather than widening the
   runner's surface.

**N9 — Owner rulings (amendment 2, 2026-11-22; binding resolutions to
the four seq-56 planning defects).** Each ruling below is a decided
architecture position, not an option menu; the plan implements it.

1. **Publication record — no evidence-chain append.** The frozen
   `evidence-envelope.v2` `stageName` enum has no publication name and
   `request_type` is `{plan, execute}`; bumping the envelope version is
   out of scope for this ticket. Publication therefore appends NOTHING
   to the evidence chain. The durable record is a `publication_records`
   table added in the same `crates/gh/migrations/0001_credential_audit.sql`
   migration: columns for request_id (unique), result-tree digest,
   branch, head commit SHA, PR number, PR URL, comment id, created_at;
   the writer role gets INSERT and SELECT only (no UPDATE/DELETE), the
   2-11 `execution_claims` precedent. The `credentials` consistency
   section additionally verifies each publication row against the
   request's `request:result-tree:v1` claim digest and the existence of
   its terminal envelope. The Phase 2 exit criterion is unaffected: the
   chained artifact rendered on the PR is the terminal execute envelope,
   which already exists.
2. **Crash-safe revocation — TTL is the accepted crash bound.** Tokens
   remain process-memory-only; no recoverable-secret mechanism is
   permitted (persisting a token widens exposure to disk and is
   rejected). Mint audit rows record `expires_at` (mint time + the
   platform ~1 h TTL, per ADR-0004). The consistency pairing check
   treats mint rows in three disjoint states: revoked, exception-
   recorded, or outstanding. Outstanding rows with `now < expires_at +
   5 min skew` are reported as in-flight (not defects); outstanding rows
   past that bound are loud defect findings
   (`token-expired-unrevoked`, classification crash-loss) requiring
   operator disposition, exactly like any other consistency defect.
   Worst-case exposure on process loss equals the platform TTL — the
   bound ADR-0004 already accepts; no watchdog or recovery daemon.
3. **App-bot Git identity — config-pinned bytes.** The result-tree
   artifact is `git archive` output: tree bytes with NO commit
   metadata. Publication constructs exactly one new commit from those
   bytes; there is no pre-existing commit to preserve, verify, or
   rewrite. `config/github-app.v1.toml` gains required fields
   `bot_name` and `bot_email` (operator fills after App registration
   with GitHub's `<app-slug>[bot]` /
   `<bot-user-id>+<app-slug>[bot]@users.noreply.github.com` values).
   Author AND committer are set to exactly these configured bytes (via
   `GIT_AUTHOR_*`/`GIT_COMMITTER_*` env on the commit invocation);
   any comparison uses exact byte equality against config; rotation is
   a config change. No GitHub API identity lookup at publish time; the
   live smoke (N6) asserts GitHub attributes the PR to the App bot.
4. **Final-test-inputs query — digest-anchored, additive.** Authorized:
   one additive read-only method on the execution persistence repo
   (`crates/orchestration/src/execution/persistence.rs`) that, given
   `(request_id, result_tree_digest)`, returns the unique completed
   operation whose recorded outputs contain that digest, exposing its
   durable `input_digest_set` plus stage/attempt metadata. Selection is
   anchored on the claimed digest — never "latest" — and fails closed
   on zero or multiple matches. Publication consumes it read-only.

**N10 — Revocation-failure evidence representation (amendment 3,
2026-11-22; binding resolution to the seq-57 defect — "Option B").**
The seq-57 critique correctly identified a contradiction between the
original N2/AC2 (revocation failure = typed policy exception in the
request's evidence envelope) and N9.1 (publication appends nothing to
the chain) given that the terminal execute envelope is sealed before
`salsa publish` runs. Binding resolution, adopted WITHOUT modifying
ADR-0004:

- A failed revocation during the post-terminal publication step is
  recorded as (1) a typed exception on the mint's credential-audit row,
  (2) a loud non-success outcome of the `salsa publish` invocation
  (non-zero exit, explicit security-event message), and (3) a
  `credentials` consistency-section defect that persists until operator
  disposition. It is NOT appended to the request's evidence chain.
- Why this conforms to ADR-0004 as written: the ADR requires the
  envelope exception "so the evidence cannot claim a bound that was not
  enforced." A publication credential is minted after the request's
  envelope is sealed; the sealed envelope asserts nothing about this
  credential, so there is no enforcement claim to correct. The
  invariant the ADR protects — enforcement failure is never silent and
  is quantifiable over mint rows — is carried entirely by the audit
  ledger plus the consistency check, which ADR-0004 itself designates
  as the mint/revocation system of record.
- Forward constraint: if a later phase moves publication in-workflow
  (pre-terminal, under an envelope version with a publication stage),
  the in-envelope exception requirement binds again for that shape.
  Record this boundary in the exit report's gap-ledger row.

**N10a — Credential-defect disposition contract (amendment 4,
2026-11-22; binding resolution to the seq-58 defect).** Defines the
operator-disposition mechanics N10 references. This deliberately reuses
the existing identity gate and the immutable-row house pattern; it does
NOT touch the evidence chain or the 2-14 chained-disposition machinery.

- **Anomaly targets (closed set):** exactly two defect classes in the
  `credentials` consistency section: (1) mint rows carrying a
  revocation-failure exception; (2) `token-expired-unrevoked` rows
  (outstanding past `expires_at` + 5 min skew, N9.2 crash-loss).
- **Storage:** a `credential_dispositions` table in the same
  `crates/gh/migrations/0001_credential_audit.sql` migration: columns
  id, mint_row_id (FK to the audit table, UNIQUE — at most one
  disposition per mint row), resolver principal, note (non-empty),
  created_at. Writer role gets INSERT and SELECT only (immutable rows,
  the `execution_claims` precedent).
- **Identity gate:** recording a disposition requires
  `IdentityPolicy::require(resolver, Action::ResolveEscalation)`
  fail-closed. Ruling: reusing the existing `resolve-escalation` action
  for credential-defect disposition is authorized — it is the same
  operator-reserved semantic (acknowledging and closing a defect); no
  new action enters the closed vocabulary.
- **Recording CLI:** `salsa gh resolve-credential <mint-row-id>
  --resolver <principal> --note <text>`. Refuses fail-closed when: the
  identity gate denies; the mint row does not exist; the row is not in
  a defect state (revoked cleanly, or still in-flight); or a
  disposition already exists (idempotent error, nothing written).
- **Semantics:** a disposition records that the operator reviewed the
  exposure and accepts the TTL bound. It never retroactively marks
  revocation successful; audit rows stay immutable and the pairing
  check still reports the row — as a resolved finding, not a defect.
- **Checker exit transition:** the `credentials` section lists every
  anomaly with its disposition state. Any undispositioned anomaly =
  defect = `salsa check consistency` non-success exit. Dispositioned
  anomalies are reported (resolver, note, timestamp) but do not fail
  the check. All other mint rows must be revoked or in-flight; anything
  else is a defect regardless of disposition.

### Operator preconditions (not builder work)

The operator must register the GitHub App ("FAB"), install it on the
target repository with contents RW + pull requests RW + metadata R,
and store the private key outside the worktree with
`SALSA_GITHUB_APP_PRIVATE_KEY_PATH` and config values in
`config/github-app.v1.toml`. Until then, all live (`--ignored`,
env-gated) validation is deferred; mock-backed DoD is sufficient to
merge this ticket.

### Out of scope

Auto-merge and bypass actors (gap ledger #21), token-broker service,
webhook ingestion, PR review bots, check runs, signing, multi-repo
installations, any change to frozen schemas or locked files.

## 3. Acceptance criteria

1. `config/github-app.v1.toml` exists (no secrets), loads fail-closed in
   `crates/gh`; private-key path rules enforced and unit-tested.
2. Credential service mints downscoped installation tokens and revokes
   them deterministically; tokens never appear in disk, logs, errors,
   evidence, or audit rows (tested); revocation failure produces the
   typed audit-row exception plus a loud non-success outcome plus a
   `credentials` consistency defect until operator disposition (N10).
3. `credential_audit` migration registered; `salsa check consistency`
   `credentials` section enforces mint↔revocation/exception pairing over
   the mint rows themselves.
4. `publisher` role granted open-pr and held by `service/orchestration`;
   publication refuses before any GitHub call without the grant.
5. Publication step: digest-verified admission from
   `request:result-tree:v1`, branch + draft PR + rendered evidence
   envelope comment + durable publication record row (N9.1), fail-closed
   errors, digest-keyed idempotency on conflicts — all mock-tested.
6. Live smoke test exists (`--ignored`, `SALSA_GITHUB_LIVE=1`-gated)
   implementing ADR-0004 conformance check 1; skipped cleanly when
   ungated.
7. DoD green from `crates/` (fmt, clippy `-D warnings`, workspace
   tests) + `contracts/tests` npm suite untouched and green; no locked
   file modified; no model-name literal outside `config/`; exit report
   at `docs/reports/phase-2/SALSA-2-13-exit-report.md`.

## 4. Dependencies

SALSA-2-06 (identity enforcement — merged), SALSA-2-11 (execution
workflow terminal shapes: `request:result-tree:v1` claim, canonical
archive bytes, escalation path — must be merged before dispatch).

## 5. Permitted new dependencies

No new external packages. `crates/gh` may add direct dependencies on
already-locked workspace crates and on `reqwest` 0.12 (rustls features,
as used by intake/salsa-cli) and `jsonwebtoken` 10.4 (already in
`Cargo.lock`). Anything else = escalate.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace`; DB-gated
suites (`--ignored`) for the new audit table and checker section using
the standard disposable-DB recipe; `cd ../contracts/tests && npm test`
unchanged and green. Live smoke deferred to operator preconditions.
