# Agent instructions — SOLO Factory

You are executing **one sprint ticket** in this repository. You will be told
which one. Do not start, continue, or prepare work for any other ticket.

## Read these before writing anything

1. Your assigned ticket: `docs/tickets/phase-1/SF-1-NN-*.md`
2. The rules of engagement: `docs/tickets/phase-1/README.md` — binding for
   every ticket.
3. `.lockedfiles` — globs you must never create, modify, or delete.
   This includes the ticket files themselves.
4. Only the spec documents your ticket cites (see map below). Do not read
   the whole docs tree; tickets are self-contained on purpose.

## Spec document map

| Citation in tickets | Path |
|---|---|
| reference architecture §N | `docs/architecture/reference-architecture.md` |
| ADR-000N | `docs/architecture/adr/ADR-000N-*.md` |
| risk-tiers / policy | `docs/policies/risk-tiers.md` |
| schemas / envelopes | `contracts/schemas/*.v0.schema.json` |
| stage contracts | `contracts/stages/*.json` (created by SF-1-16) |

Schemas and specs are **frozen**. Code conforms to them — never the
reverse. If your ticket appears to require changing a locked file or a
schema: **STOP**, write the exact conflict to
`docs/reports/phase-1/escalations.md`, and end your run. Do not interpret,
do not work around.

## Non-negotiables (duplicated from the ticket README for safety)

- Implement only your ticket's acceptance criteria; Out-of-scope items are
  forbidden even if trivially easy.
- New dependencies: only those your ticket's "Permitted new dependencies"
  section names. Anything else = escalate.
- Done means: `cargo fmt --check`, `cargo clippy --workspace --all-targets
  -- -D warnings`, `cargo test --workspace` all green from `crates/`, plus
  your ticket's Validation section.
- Exactly one commit, subject `SF-1-NN: <ticket title>`. **Never add
  `Co-authored-by` or any other trailer.** Never commit `research/` or
  `.tmp/`.
- Deliverable reports (spike report, exit report, escalations) go in
  `docs/reports/phase-1/` — the only docs path you may write to.

## When you finish

State which acceptance criteria are met (all must be), paste the DoD
command results, and stop. Do not pick up the next ticket.
