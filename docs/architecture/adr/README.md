# ADR conventions

## Process honesty at n=1

These ADRs are authored, reviewed, and accepted by a single operator with an
AI architect. There is no committee to simulate. What stands in for
independent review:

- **Independent critique:** each ADR batch is roasted by a separate model
  session with a fresh context (the factory's own critique discipline applied
  to its own design docs). Material findings force a revision before
  acceptance.
- **Batch dates:** ADR-0001 through ADR-0008 share status dates because they
  are produced, revised, and will be accepted as the Phase 0 package, not
  because eight decisions were made in one sitting.

## Lifecycle

- **Status values:** `Draft` → `Accepted` → (`Superseded by ADR-NNNN` |
  `Amended <date>`).
- **Acceptance happens at a freeze, after a clean critique.** An ADR is
  `Draft` while its package is in the author→critique→revise loop, and may be
  rewritten in place during that loop — in-place revision of drafts is the
  loop working, not a lifecycle violation. **Freeze criterion:** the package
  freezes (and ADRs become `Accepted`) only after an independent critique
  round returns **zero material findings** — not merely after the previous
  round's findings were addressed, because fixes themselves can introduce
  defects and must survive a critique before being trusted.
  **"Material" is defined mechanically, not judged by the operator on
  freeze day:** any finding the critique itself ranks at its two highest
  severity levels (🔴 critical / 🟠 high, or the reviewer's equivalent
  scale) is material and blocks freeze. Lower-ranked (🟡/⚪) findings do
  not block freeze but **each requires a recorded disposition before it**
  — a fix in the freeze commit, or an accepted-with-reason entry in the
  gap ledger or commit message. An undispositioned finding of any rank
  blocks freeze.
- **Process corrections, on the record:** earlier commits that labeled
  in-flight Phase 0 ADRs "Accepted" were mislabeled. The 2026-11-16 freeze
  (commit `2452ca0`) was **premature by the criterion above** — it was
  stamped in the same commit as the round-2 fixes, and critique round 3
  subsequently found material defects in that freeze-commit text. That
  freeze is rescinded: ADR-0001 … ADR-0008 return to `Draft` and will be
  accepted at the first critique round with zero material findings. The git
  history of both corrections is retained deliberately as evidence of the
  critique loop.
- **After acceptance**, an ADR is never edited to say something different;
  material changes produce a superseding ADR or a dated **Amendment** section
  appended to the original. Typo/clarity fixes are allowed and noted in git
  history.
- Every ADR cites corpus traceability IDs (SF-DEC/SF-ORCH/SF-Q/SF-CON) where
  the private evidence corpus informed the decision.
- ADR files are risk-tier T3 (see `docs/policies/risk-tiers.md` and
  `.lockedfiles`): agents may propose changes, only the human merges them.

## Index

| ADR | Decision |
|---|---|
| ADR-0001 | Durable orchestration via Restate |
| ADR-0002 | Control plane in Rust |
| ADR-0003 | Agent runtime: supervised headless CLI agents + versioned skills |
| ADR-0004 | Identity: GitHub App, scoped installation tokens |
| ADR-0005 | One control plane, two execution planes (Linux containers + macOS) |
| ADR-0006 | Thin model gateway (routing, budgets, attribution) |
| ADR-0007 | Observability: evidence / OTel / economics, separated |
| ADR-0008 | Token efficiency: minimum viable context |
