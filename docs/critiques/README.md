# Critique records

Verbatim outputs of the independent critique rounds that the Phase 0 freeze
criterion (see `docs/architecture/adr/README.md`) runs on. Each round was
produced by a **persistent reviewer context** — separate from, and with no
access to, the authoring context, but continuous with its own prior rounds
**by design**: every round from 2 on opens by verifying the previous round's
findings against the fixes, which a fresh session could not do. The property
that stands in for independent review is independence *from the author*,
which held throughout; reviewer continuity is the mechanism that makes
fix-verification possible, not a compromise of it. Each round ran against
the then-current commit and was dispositioned by the next "Revise Phase 0
per critique round *N*" commit.

Provenance, stated honestly:

- These files were committed **retroactively at round 9**. During rounds 1–8
  they lived only in gitignored scratch space (`.tmp/`), so their git
  timestamps postdate the rounds they document; the round order is attested
  by the revision-commit subject chain, not by these files' commit dates.
  From round 9 on, each round's critique is committed together with the
  revision commit that dispositions it.
- Commit ids cited **inside** the critique texts that predate the round-9
  metadata rewrite (recorded in `docs/architecture/adr/README.md`) are
  orphaned and left as written — these are verbatim records, not living
  documents. The subject-line chain is the durable anchor.
- This directory is risk-tier **T3** (`.lockedfiles`): acceptance evidence is
  append-only in spirit — a new round adds a file; nothing here is edited.
