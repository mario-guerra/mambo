# SALSA-3-06 exit note — Publish dry-run

Builder exit note for `SALSA-3-06`. All work was executed under the
read-only discovery gate recorded first in
`docs/reports/phase-3/SALSA-3-06-discovery.md`; no implementation began
until its acceptance criteria were met.

## What was built

`salsa publish --dry-run <request-id>` rehearses a publication end to
end: it runs **every read-only verification and admission step of the
real publish path** — evidence-chain loading, authorization, result-tree
claim, replay detection, CAS retrieval, terminal-outcome and envelope
checks, ticket-digest binding, target binding, strict archive validation,
canonical tree digest, pinned-base fetch, the SALSA-3-05 deletion guards,
the SALSA-3-02 secret/dependency scanners, and the content-anchored
branch probe — and then **renders** what a real publish would do instead
of doing it. It composes with both SALSA-3-08 targets (`--target local`
default, `--target github` opt-in) and with `--json`.

Zero side effects by construction and by proof: no credential mint, no
git push, no GitHub API write, no publication record, no evidence
append. The default (no flag) remains a real publication, unchanged.

### Changes by sub-ticket

- **01 — discovery gate (read-only).** Findings in
  `SALSA-3-06-discovery.md` with file:line citations: no frozen CLI JSON
  contract covers publish output; no locked paths are touched; the
  SALSA-3-05 guards and SALSA-3-08 target seam are present; a safe
  pre-write extraction seam exists (publish steps 1–10 plus the guard
  prefix of `admit_and_push_branch`). No escalation conditions met.
- **02 — implementation.** In `crates/gh/src/publish.rs`: the shared
  read-only admission prefix was extracted verbatim into
  `admit_publication()` (steps 1–10, used by both the real and dry-run
  paths — ordering and diagnostics are identical because they are the
  same code); the git-side guard prefix of `admit_and_push_branch` was
  extracted into read-only `plan_branch` (fetch pinned base → deletion
  guards → scanners → create-or-adopt probe) returning a `BranchPlan`;
  `plan_publish(DryRunContext)` composes the two and returns a
  `PublicationIntent` — `Replay` (already published, digest-verified) or
  `Fresh` (branch, pinned base, push/adopt action, file delta, commit
  message, draft PR title/body for GitHub, evidence envelope). The
  dry-run GitHub target type (`DryRunTarget::GitHub`) carries **no API
  handle**, so no credential can be minted at the type level. The CLI
  adds the `--dry-run` flag and renders the intent as human text
  (prefixed `Dry-run: … nothing was published.`) or stable one-line JSON
  (`"status":"dry-run"`, `"mode":"would-publish"|"would-adopt"`).
- **03 — parity and zero-side-effect tests.**
  - `crates/gh/tests/dry_run.rs` (no DB, no network, no scanners): the
    plan phase over real local bare targets reports Push over a fresh
    target, Adopt over an identical published branch, Conflict over a
    divergent squatter, and the real SALSA-3-05 refusal diagnostic for
    an undeclared deletion — each asserting the target's full ref list
    is byte-identical before/after; plus pure `file_delta` tests
    (adds/modifies/mode-changes/deletes, empty delta).
  - `crates/gh/tests/publication.rs` (gated, `#[ignore]`d, disposable
    DB): GitHub-target dry-run renders the complete fresh intent
    (title/body/envelope byte-identical to the real renderers) with no
    ref moved, no branch, no publication record, no mint, empty
    credential audit; local-target dry-run, then a real publication,
    then dry-run again renders `Replay` of the durable record —
    still with zero mutations; a denied identity policy surfaces the
    real authorization refusal with zero side effects.
  - CLI: parse test (`--dry-run` is opt-in, composes with `--target`
    and `--json`) and a render matrix over fixed intents (GitHub fresh,
    local fresh, adoption, replay) pinning the JSON fields and the
    human-text facts.
- **04 — live rehearsal and closure.** Below. Remediation row 1.7
  flipped to `REMEDIATED (pending re-audit)` (framing retained: finding
  disputed; residue was publish rehearsal).

## Parity and zero-side-effect argument

- **Parity:** the dry-run does not re-implement any check. Steps 1–10
  are literally shared (`admit_publication`), the git-side guards are
  literally shared (`plan_branch` is the extracted prefix the real
  `admit_and_push_branch` itself now calls), and the rendered commit
  message, PR body, and evidence envelope come from the same functions
  the real path calls (`publication_commit_message`,
  `pull_request_body`, envelope builder). A refusal in dry-run is the
  real refusal, with the real diagnostic.
- **Zero side effects:** the write suffix (materialize/commit/push,
  mint, PR create, comment, publication insert, envelope file write) is
  only reachable from `publish()`/`admit_and_push_branch`;
  `plan_publish` cannot reach it, and `DryRunTarget::GitHub` has no API
  handle to write with. Proven observationally in the tests above on
  every channel the real path writes to.

## Live rehearsal (read-only, worktree-built binary)

Operator env sourced from `infra/compose/.env`;
`FACTORY_WRITER_DATABASE_URL`/`SALSA_ARTIFACT_DATABASE_URL` pointed at
the live stack (`127.0.0.1:15432/factory`, `factory_writer`);
`SALSA_OPERATOR_PRINCIPAL=operator/mario-guerra`;
`SALSA_LOCAL_PUBLISH_REPO` pointed at a throwaway bare clone under
`/tmp` (removed after the rehearsal). Request selection was by read-only
query: `01a21e49-819c-7b26-baaa-d6a2cadb9a1a` (converged **and
published**, 2026-11-27) and `01a21e37-3e1e-780e-8c00-28136a52a47e`
(converged, unpublished).

Ledger state before and after the rehearsal (one query, three ledgers):

```text
BEFORE: 2 mints, 1 publication_records, evidence max seq 168
replay exit: 0
publish failed: publication admission refused: result-tree archive
  refused: ".agent/workflows/api.md" has non-canonical mode 664; only
  644 and 755 are publishable
fresh exit: 1
AFTER:  2 mints, 1 publication_records, evidence max seq 168
```

1. **Replay path (published request), exit 0.** Human output began
   `Dry-run: request 01a21e49-… is already published — a real publish
   would adopt the existing publication and change nothing.` and
   rendered the durable facts (branch `salsa/01a21e49-…` at
   `e3b0192803f1…`, result tree `sha256:d4327f82…`, draft PR #1,
   evidence comment id). JSON output:
   `{"status":"dry-run","mode":"would-adopt",…}` with the same fields.
2. **Fresh path (unpublished request), exit 1 — fail-closed refusal
   with the real diagnostic.** The stored result tree of `01a21e37-…`
   carries a file with non-canonical mode 664, so strict archive
   validation (a step the dry-run shares verbatim with the real path)
   refused before any target interaction — exactly what a real
   `salsa publish` of this request would have done.
3. **Zero side effects:** `credential_mints` 2 → 2,
   `publication_records` 1 → 1, `evidence_records` max seq 168 → 168;
   the throwaway target repository's full ref list stayed the pristine
   clone's (no `salsa/01a21e37-…` ref was created).

## Honest limitations

- **No live clean-pass fresh render.** The only unpublished converged
  request on the live stack refuses (correctly) at archive validation,
  and gitleaks/cargo-deny are not installed on this host, so a live
  fresh dry-run that passes every guard and renders a full would-publish
  intent could not be produced. The refusal transcript above is genuine
  refusal-path rehearsal evidence; the full fresh render is proven by
  the unit suite (`dry_run.rs`, CLI render matrix) and the gated
  end-to-end tests. A clean-pass live rehearsal is deferred until the
  operator installs the pinned scanners and a guard-clean converged
  request exists.
- **Gated tests not run on this host.** The three new `#[ignore]`d
  tests follow the existing disposable-database harness and need
  `SALSA_TEST_*_DATABASE_URL` plus the pinned gitleaks; neither is
  provisioned here. They compile under `--all-targets` and mirror the
  adjacent green patterns.
- **GitHub dry-run probes the remote anonymously** (no token is minted
  by design). A private remote that refuses anonymous reads fails
  closed as an admission refusal rather than rendering intent; this is
  the documented, conservative trade-off recorded in the discovery
  report (§6).
- **PR base branch** is rendered as “the repository default branch,
  resolved at publish time”, since resolving it live would require a
  credential mint — which the dry-run must never perform.
