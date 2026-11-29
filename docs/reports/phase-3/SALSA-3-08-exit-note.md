# SALSA-3-08 exit note — Local publication target (the golden path)

Builder exit note for `SALSA-3-08`. Authority for the golden path is
ADR-0010 (deployment topology), cited here and not modified. All decisions
were taken under the written decision ledger
(`docs/reports/phase-3/SALSA-3-08-decision-ledger.md`), produced by the
read-only validation gate before any implementation began.

## What was built

`salsa publish <request-id>` now defaults to the **local** target and
publishes the verified result tree as the non-forced branch
`salsa/<request-id>` on an operator-named local Git repository
(`SALSA_LOCAL_PUBLISH_REPO`, bare or working clone), with zero GitHub
credentials, zero GitHub API calls, and zero credential-ledger rows.
GitHub publication is unchanged and explicitly opt-in via
`--target github`.

### Changes by sub-ticket

- **01 — validation gate.** Decision ledger written first; every
  implementation-relevant discovery claim re-verified against the current
  tree with file:line citations. One stale discovery claim
  (`GitHubAppConfig` field list) recorded as *incomplete*; no claim
  invalidated the plan.
- **02 — target resolution.** `--target <local|github>` ValueEnum on
  `salsa publish` (default `local`); exactly one target per invocation
  (duplicate flags are a clap error). A missing/empty/non-directory
  `SALSA_LOCAL_PUBLISH_REPO` fails immediately after request-id parsing —
  before any database read, credential mint, GitHub API call, or git
  action. GitHub App config, private key, API client, and remote URL are
  loaded only for the explicit `github` target.
- **03 — shared admission.** `publish()` keeps a single shared pipeline
  (authorization → claim → replay → CAS → terminal outcome → envelope →
  ticket digest → target binding → strict archive validation → canonical
  digest) and dispatches on `PublishTarget` only afterwards. The git-side
  guards live in the extracted, target-agnostic
  `admit_and_push_branch(...)`: fetch pinned base → SALSA-3-05 deletion
  guards → SALSA-3-02 secret/dependency scanners → content-anchored
  create-or-adopt. No admission logic is duplicated per target; local has
  no unverified-tree bypass (it consumes the same `ValidatedTree` from the
  evidence-bound archive).
- **04 — isolated local git publication.** `publish_local` drives
  `admit_and_push_branch` against the local path remote with no token and
  the fixed identity `salsa-factory <salsa-factory@localhost>`. All work
  happens in an isolated temporary workspace; the target repository is
  touched only as a remote, so its worktree, index, `HEAD`, and every
  pre-existing ref stay byte-identical. The only possible mutation is the
  non-forced creation of `salsa/<request-id>`; existing identical content
  is adopted without a ref update, divergent content is a `Conflict`.
- **05 — persistence, evidence, rendering.** Migration
  `gh/0002_publication_target.sql` (applied only via `salsa migrate`) adds
  `target` ('github'|'local') to `publication_records`, relaxes the three
  PR-shaped columns to nullable, and adds the named CHECK
  `publication_records_target_shape` (github ⇒ all three present, local ⇒
  all three absent). `PublicationRecord` carries `target: PublicationTarget`
  and `Option<_>` PR fields. The rendered evidence envelope — identical in
  content to the GitHub PR comment — is written to
  `salsa-publication-<request-id>.md` in the operator's working directory
  on first publication; replay returns the durable facts without
  re-rendering. Human and `--json` output are target-aware (`target`,
  `evidence_path`, review/merge instructions for local).
- **06 — tests, docs, DoD.** See below; `infra/compose/README.md` gained
  the six-step golden-path walkthrough (clone → `.env` secret → compose up
  → submit → publish/review the local branch → merge through the
  operator's own Git workflow) plus the `uploadpack.allowAnySHA1InWant`
  prerequisite, and GitHub publication is documented under an explicitly
  optional team-operation heading.

## Decisions taken under the ledger

- Entry point: extend `salsa publish` with `--target`, not a new command.
- Default flip to `local` per ADR-0010; `github` keeps every existing
  prerequisite and behavior.
- Step-8 target-binding repository equality stays GitHub-only; for local
  targets containment is enforced by fetching the pinned base from the
  target itself (fail-closed).
- Replay is digest-anchored and target-blind: a request already published
  keeps its original target's durable facts regardless of the flag.
- Fixed local bot identity constants (no config exists on the local path
  to pin one).
- Envelope delivery failure after a durable publication is still a
  command failure (the operator contract is the envelope file).

## Test evidence

New coverage:

- `crates/gh/tests/local_publication.rs` (non-DB, runs in CI): bare-target
  publication mutates exactly one ref with correct parent and identity;
  working-clone target keeps `HEAD`, index, and dirty worktree
  byte-identical; same-content re-publication adopts without a ref update;
  divergent `salsa/<request-id>` fails closed with an unchanged ref set;
  an undeclared deletion is refused by admission with an unchanged ref
  set. Fixtures use empty changed sets (or refuse in admission first) so
  no scanner binary is required.
- `crates/gh/tests/publication.rs`:
  `local_publication_pushes_branch_records_local_row_and_mints_nothing`
  (DB-gated, `#[ignore]`): end-to-end local publication with a durable
  local-shaped record, `credential_mints` count 0, no API double in
  existence, envelope markdown bound to the publication marker and
  digest, and replay adoption.
- `crates/gh/tests/credential_store.rs`: local record round-trip (NULL PR
  fields) and both mixed-shape CHECK refusals.
- `crates/gh/src/persistence.rs`: target text round-trip unit test.
- `crates/salsa-cli` parse test: default `local`, explicit `github`,
  unknown target refused, duplicate `--target` refused.

### DoD results (from `crates/`, toolchain 1.100.0)

| Command | Result |
|---|---|
| `cargo fmt --check` | clean, no diff |
| `cargo clippy --workspace --all-targets -- -D warnings` | green, zero warnings |
| `cargo test --workspace` | all suites green, 0 failures (DB-gated and scanner-gated tests ignored by design) |

## Honest limitations / deferred live evidence

- The worktree used for this build has no compose stack and no
  `infra/compose/.env`; per incident E3-06 hygiene no live DB-backed test
  was run. The following are therefore deferred to the next dogfood run
  on the live stack: applying `gh/0002` via `salsa migrate` against the
  real `factory` database; the `#[ignore]`d DB-gated publication suite
  (including the new local e2e); and a real `salsa publish` of a converged
  request against an operator repository.
- `gitleaks`/`cargo-deny` are not on PATH here; the scanner-spawning
  gated tests remain ignored, as before this ticket. The non-DB local
  tests were designed (per the ledger) not to need them.
- The migration is additive-with-constraints on `publication_records`;
  existing rows (all GitHub-shaped) satisfy both new CHECKs by
  construction, but that is asserted from schema reasoning, not against
  live data — covered by the deferred `salsa migrate` run.
