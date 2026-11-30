# SALSA-3-08 — Local publication target (the golden path)

**Sprint:** 3 / W0 · **Priority:** P0 · **Effort:** M · **Status:**
MERGED (discovery 4091c38; implementation 6f96df8 — `local` is the
default publication target per ADR-0010: zero credentials, shared
admission, isolated non-forced push, target-aware durable record via
gh/0002, golden-path docs in infra/compose/README.md; live e2e evidence
deferred to next dogfood per exit note. 3-06 UNBLOCKED).

**Depends on:** SALSA-3-05 (merged guard seam). Touches `crates/gh`,
`crates/salsa-cli`, `infra/compose/README.md`.

**Spec basis:** ADR-0010 as amended 2026-11-29 (decision 2: golden
path, two-target publication); Phase-3 SCOPE Amendment A2 / W0-8.

## 1. Why

ADR-0010's operator ruling: first-run friction decides adoption. A
curious adopter will clone and start a container; they will not
register a GitHub App before seeing the factory work. GitHub touches
exactly two seams — W2 intake (future, additive) and publication. This
ticket makes publication work with **zero GitHub credentials** by
pushing the verified result tree to a local repository as a new
branch, making "clone → one model secret → compose up → submit →
review a local branch" the complete golden path.

## 2. Verified facts (build against these)

- Publication already abstracts its remote:
  `PublishContext.remote_url` is documented as "https in production;
  tests inject local bare repositories"
  (`crates/gh/src/publish.rs`). The git plumbing
  (`init_repo`/`fetch`/`push_commit`/`ls_remote_head`/
  `remote_tree_files` in `crates/gh/src/gitwork.rs`) is
  transport-agnostic; local paths work as git remotes natively.
- What is GitHub-specific in `publish`/`publish_with_token`: the App
  credential mint + revocation, the authenticated token threaded into
  git operations, and the draft-PR create-or-adopt + evidence-envelope
  comment via the `GitHubApi` trait.
- Branch naming and idempotency already exist target-agnostically:
  `publication_branch(request_id)` → `salsa/<request-id>`-style ref;
  create-or-adopt verifies content by canonical tree digest and
  refuses a same-name branch with different content
  (`PublishError::Conflict`).
- Publication outcomes are chain-recorded (`PublicationRecord`,
  `publication_records` table).

## 3. Required change

1. **Target abstraction**: `salsa publish <request-id>` resolves a
   publication target — `local` (default) or `github` — from
   configuration (and/or an explicit `--target` flag; precedence
   designed in the plan). The GitHub path must behave exactly as
   today when selected.
2. **`local` target semantics** (ADR-0010 decision 2):
   - pushes the verified result tree as the standard publication
     branch to a configured local repository path (a working clone or
     bare repo on the operator's filesystem);
   - **never** touches the working tree, index, HEAD, or any existing
     branch of that repository; create-or-adopt with the same
     content-digest conflict refusal as the GitHub path;
   - requires zero credentials; no mint, no revocation, no `GitHubApi`
     call of any kind (assert in tests: the API trait is never
     invoked);
   - runs the **same admission gates** (ticket-digest measure,
     SALSA-3-05 diff guards) before any side effect;
   - records the publication on the evidence chain with the target
     identified, same durable idempotency as the GitHub path;
   - prints the exact review commands on success
     (`git diff main...<branch>`, merge instructions) — the evidence
     envelope that would have been a PR comment is written next to
     the push as a file or printed reference the operator can read.
3. **Operator docs**: `infra/compose/README.md` gains the golden-path
   walkthrough (clone → `.env` model endpoint → compose up → submit →
   review branch → merge), and moves GitHub App setup under an
   explicitly optional "team operation" heading (ADR-0010
   consequence).

## 4. Acceptance criteria

1. [x] End-to-end test against a local repository: publish lands
   `salsa/<request-id>` with the verified tree; working tree, HEAD,
   and all pre-existing branches are byte-for-byte untouched; republish
   of identical content adopts (no duplicate); same branch with
   different content refuses.
2. [x] Zero-credential assertion: the `local` path completes with no mint
   row, no revocation row, and no `GitHubApi` invocation.
3. [x] Guard inheritance: an undeclared-deletion tree (SALSA-3-05 fixture)
   refuses on the `local` target with the same admission error.
4. [x] The `github` target is behaviorally unchanged (existing publish
   tests still pass unmodified or with mechanical-only updates).
5. [x] Golden-path walkthrough present in `infra/compose/README.md`.
6. [x] DoD green from `crates/`. (No audit row: cite ADR-0010 in the exit
   note; no remediation-plan edit.)

## 5. Out of scope

Dry-run (SALSA-3-06); W2 issue intake; any change to GitHub App
identity or credential policy; multi-remote fan-out; publishing to
non-git destinations; auto-merge of the local branch (review and
merge are the operator's, always).

## 6. Permitted new dependencies

None. Local-path git remotes use the existing git plumbing.
