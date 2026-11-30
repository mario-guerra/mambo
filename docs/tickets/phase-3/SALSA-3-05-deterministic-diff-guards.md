# SALSA-3-05 — Deterministic diff guards at publish admission (E2-22 fix)

**Sprint:** 3 / W0 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (7bc1b9a)

**Depends on:** nothing, but **serializes the publish chain**: 3-08
and 3-06 build on this ticket's guard seam, and 3-02's scanners plug
into it. First of the four publish-path tickets. Touches
`crates/gh` (publish admission), `crates/stage-runner` (if the
root-cause investigation lands there), tests.

**Spec basis:** audit row 1.15; remediation plan row 1.15; escalation
E2-22 (`docs/reports/phase-2/escalations.md`, OPEN); Phase-3 SCOPE
W0-5; ADR-0010 (guards must hold for every publication target).

## 1. Why — a live defect, not a hypothetical

PR #1 (the Phase-2 exit publication) silently deleted
`infra/compose/.env.example` from the repository when merged.
Verified post-mortem facts (E2-22):

- The file was tracked but gitignore-matched (`.gitignore` lines 17–18
  ignore `.env.*`; the file had been force-added). It was the **only**
  tracked-but-ignored file in the repo
  (`git ls-files -ci --exclude-standard`).
- The published result tree (`e3b0192`) did not contain it, so the PR
  diff recorded a deletion nobody asked for. Review GO, tests PASS,
  and publish admission all accepted it.
- The publication worktree commit path uses `git add -A`
  (`crates/gh/src/gitwork.rs:170`, in `commit_worktree`) after
  `materialize(tree, work)` writes the validated result tree over a
  fetched pinned base (`crates/gh/src/publish.rs`,
  `publish_with_token`). `git add -A` is gitignore-sensitive, and the
  upstream result tree itself may already lack the file — **the ticket
  must locate the first point in the pipeline (sandbox workspace
  materialization → stage-runner export → publish materialize) where
  the file disappears** and fix tree fidelity there.

The class is worse than one file: nothing today refuses a result tree
that deletes arbitrary files — including tests — without declared
justification.

## 2. Required change

### Part A — tree fidelity (the E2-22 root cause)

1. Find and fix the gitignore-sensitivity so that a
   tracked-but-ignored file in the pinned base survives into the
   published tree unchanged, at whichever layer drops it. Candidate
   sites to investigate (verified seams): workspace checkout for the
   sandbox, stage-runner git-bundle export (`crates/stage-runner`),
   and `materialize` + `commit_worktree` in `crates/gh`.

### Part B — fail-closed admission guards

2. **Unexplained-deletion guard**: at publish admission (the existing
   fail-closed seam — `PublishError::Admission`,
   `crates/gh/src/publish.rs`), compute the file-level delta between
   the pinned base and the validated result tree. Any deleted path
   refuses publication unless the change set carries an explicit,
   reviewable deletion declaration (design the declaration's carrier
   in the plan — it must be visible to review, not buried; the plan
   authority boundary applies if it wants to touch frozen contracts:
   STOP and escalate rather than extend a schema).
3. **Test-deletion/weakening guard**: deletions or modifications under
   test paths (`crates/**/tests/**`, `#[test]`/`#[tokio::test]`
   function removals in modified files, `contracts/tests/**`) refuse
   publication without the same declared justification.
4. Guards are **target-agnostic**: they operate on base vs tree before
   any transport, so SALSA-3-08's `local` target inherits them without
   modification (ADR-0010 consequence: "both targets from day one").

## 3. Acceptance criteria

1. [x] A regression test reproducing E2-22: a pinned base containing a
   tracked-but-ignored file publishes to a tree that still contains
   it, byte-identical.
2. [x] Admission refusal tests: (a) a result tree silently deleting a file
   refuses with a message naming every undeclared deleted path; (b) a
   tree deleting a test function/file refuses; (c) the same trees with
   a well-formed declaration pass; (d) a declaration naming paths that
   are not actually deleted refuses (no blanket pre-authorizations).
3. [x] E2-22 closed in `docs/reports/phase-2/escalations.md` with a
   closure note citing the root-cause commit (ratified exception to
   the phase-3 reports path).
4. [x] Remediation plan row 1.15 flipped to
   `REMEDIATED (pending re-audit)`, same commit.
5. [x] DoD green from `crates/`.

## 4. Out of scope

Secret/dependency scanning guards (SALSA-3-02 plugs into this seam);
publication targets (SALSA-3-08); dry-run (SALSA-3-06); semantic diff
review quality (the probabilistic review stage is unchanged — these
guards are deterministic backstops).

## 5. Permitted new dependencies

None. Git plumbing via the existing `run_git` helpers; diff
computation from `remote_tree_files`/tree walks already in
`crates/gh/src/gitwork.rs`.
