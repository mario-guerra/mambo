# Critique records

Verbatim outputs of the independent critique rounds that the Phase 0 freeze
criterion (see `docs/architecture/adr/README.md`) runs on. Each round was
produced in a fresh session with no access to this session's context, against
the then-current commit, and dispositioned by the next "Revise Phase 0 per
critique round *N*" commit.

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
