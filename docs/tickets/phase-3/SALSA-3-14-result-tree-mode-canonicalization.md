# SALSA-3-14 — Converged result trees must be publishable: file-mode canonicalization

**Sprint:** 3 / W1 · **Priority:** P1 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** none. Touches the result-tree production seam
(expected: `crates/stage-runner` and/or `crates/orchestration`;
discovery decides).

**Spec basis:** SALSA-3-06 live rehearsal
(`docs/reports/phase-3/SALSA-3-06-exit-note.md`): converged request
`01a21e37-…`'s stored result tree contains `.agent/workflows/api.md`
with mode 664, which strict archive validation refuses ("only 644 and
755 are publishable"). The factory produced a converged result that
its own publication admission can never accept.

## 1. Why

Convergence is a promise: the pipeline ran to completion and the
result is ready to publish. A converged-but-unpublishable result tree
breaks that promise and strands spend — the request consumed its full
pipeline cost and cannot deliver. The defect class is silent until
publish time (possibly days later) and the operator's only remedy is
re-running the whole request. Publishability must be guaranteed at
result-tree *creation*, where the fix is a one-time canonicalization,
not at publish, where the only option is refusal.

## 2. Required change

1. **Canonicalize at creation:** wherever the pipeline captures a
   builder's output into a result-tree artifact, file modes are
   canonicalized to exactly the publishable set (644, or 755 only for
   files that are executable), before the archive is written to CAS.
   Discovery must locate the single authoritative capture seam and fix
   it there — not post-process in publish.
2. **Enforce at convergence:** the same strict archive validation the
   publish path applies (`validate_archive` in `crates/gh`) runs
   against the result tree before a request may converge, so any
   future unpublishable-tree defect fails the run visibly at
   production time instead of at publish time. If reusing the `gh`
   validator from the producing crate crosses a dependency boundary,
   escalate rather than duplicating validation logic.
3. Existing stored artifacts are immutable history and are not
   rewritten; the known-bad request `01a21e37-…` stays refused.

## 3. Acceptance criteria

- [ ] A builder output containing a 664-mode file yields a result tree
      whose archive passes strict validation (mode canonicalized at
      capture; test proves it).
- [ ] Executable files survive as 755; non-executable as 644;
      symlinks/other special modes follow the validator's existing
      rules or are refused at capture with an actionable error.
- [ ] A deliberately unpublishable tree cannot converge: the run fails
      at result capture with a diagnostic naming the offending path
      and mode.
- [ ] No change to publish-path validation semantics (it remains the
      independent fail-closed backstop).
- [ ] CAS artifacts and evidence records remain append-only; no
      rewriting of existing trees.

## 4. Out of scope

- Re-publishing or repairing historical requests.
- Any relaxation of `validate_archive`'s accepted mode set.
- Content-level canonicalization (line endings, encodings).

## 5. Permitted new dependencies

None.
