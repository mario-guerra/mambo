# ADR conventions

## Naming amendment (2026-11-18, T3 operator-approved)

The project was renamed from **FAB — Factory for Agentic Builds** to
**SALSA — Software Assembly Line with Supervised Autonomy** (ticket
SALSA-2-00). ADR bodies are dated records and keep the old name. Where an
ADR names identifiers that were never built — the GitHub App "FAB"
(ADR-0004) and the Unix accounts `fab-factory`/`fab-worker` (ADR-0005) —
those are created under SALSA-era names when first provisioned; the ADR
text is not rewritten.

## Process honesty at n=1

These ADRs are authored, reviewed, and accepted by a single operator with an
AI architect. There is no committee to simulate. What stands in for
independent review:

- **Independent critique:** each ADR batch is roasted by a persistent
  reviewer context that is separate from, and has no access to, the authoring
  context (the factory's own critique discipline applied to its own design
  docs). The reviewer is continuous across rounds by design — each round
  verifies the previous round's dispositions, which a fresh session could not
  do; the independence that matters is from the author, not from the
  reviewer's own prior findings (`docs/critiques/README.md`). Material
  findings force a revision before acceptance.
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
  (the round-2 revision commit, subject "Revise Phase 0 per critique
  round 2; freeze Phase 0", tree `5940235e`) was **premature by the
  criterion above** — it was stamped in the same commit as the round-2
  fixes, and critique round 3 subsequently found material defects in that
  freeze-commit text. That freeze is rescinded: ADR-0001 … ADR-0008 return
  to `Draft` and will be accepted at the first critique round with zero
  material findings. The commit history of both corrections is retained as
  evidence of the critique loop, cited per the anchoring rule below.
- **History rewrite, on the record (round 9):** between critique rounds 8
  and 9 the operator rewrote the repository's commit metadata — every
  commit id changed; the file trees of all commits are unchanged. That is
  the operator's prerogative on a local, pre-publication repository, but it
  orphaned every commit-id citation made before the rewrite (an earlier
  revision of this document cited the rescinded freeze as commit `2452ca0`,
  now resolvable nowhere; the "against `<id>`" lines inside pre-rewrite
  commit messages dangle the same way) — demonstrating on this package's
  own history exactly the anchoring failure its evidence chain is designed
  to survive. Standing corrections: **(1)** normative documents cite
  commits by **subject line + tree hash** — subjects name the critique
  round, tree hashes are computed from content and survive metadata-only
  rewrites; commit ids are never load-bearing in document text. **(2)**
  Orphaned ids inside pre-rewrite commit messages stay orphaned — rewriting
  history again to repair them would repeat the offense; the subject-line
  chain ("Revise Phase 0 per critique round *N*") is the durable record of
  the loop's order. **(3)** The critique records the freeze criterion runs
  on are committed verbatim under `docs/critiques/` (previously only in
  gitignored scratch space), T3-locked like every other policy artifact, so
  the loop's acceptance evidence is in-repo rather than anchored to ids
  that can vanish; each future round's critique is committed with the
  revision that dispositions it.
- **Acceptance, on the record (round 10):** critique round 10
  (`docs/critiques/critique_10.md`, run against the round-9 revision, tree
  `611c6d2d`) returned **zero material findings** — the first round to do so
  in ten. Its two 🟡 findings (a missing `format_repairs` exclusion on the
  pre-invocation-failure conditional; provenance wording that misstated how
  the critique rounds were produced) are dispositioned as fixes in the freeze
  commit itself, which the criterion explicitly allows. ADR-0001 … ADR-0008
  move to `Accepted` in that commit; from here, material changes follow the
  supersede/amendment discipline below.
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
| ADR-0009 | Schema migration mechanism (`salsa migrate`) |
| ADR-0010 | Deployment topology: operator-owned, local-first, poller-first intake |
| ADR-0011 | Merge-policy engine: evidence-gated autonomous merge |
| ADR-0012 | Program layer: governed path from epic to sequenced work |
| ADR-0013 | Verification profiles: deterministic verifiability as the support boundary |
| ADR-0014 | Pipeline simplification: host-only endpoint, Postgres state machine replaces Restate, diagnostics deferred |
