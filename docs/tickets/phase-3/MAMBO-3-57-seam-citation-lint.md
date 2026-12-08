# MAMBO-3-57: Seam-citation lint — ticket-cited code must exist at the pinned base

- Status: PROPOSED (operator lane; pipeline frozen per 2026-12-08 ruling)
- Size: M
- Priority: P2
- Permitted new dependencies: none

## Context

MAMBO-3-46 round 10 was rejected because the plan deferred verification
of production mechanics to the builder and included a conditional
"escalate if the seam is absent" branch — the architect could not
verify, from deliverable-path-only context, that the seams the ticket
relied on actually existed. The operator fixed it manually by reading
the source and binding the verified seams into ticket §0.11
(ArtifactStore::get signature, workflow registration point, journal
boundary). That manual step is mechanizable.

This ticket adds a planning-time lint: every code seam a ticket cites
must exist at the pinned base commit, checked deterministically before
the plan is submitted or approved.

## Scope

1. A machine-readable citation convention in tickets: a `Cited seams:`
   section listing entries of the form `path[:symbol]` (file must exist;
   if `:symbol` is given, a plain-text/regex match for the symbol's
   definition in that file suffices — fn/struct/enum/trait/const name;
   no type-level analysis).
2. A deterministic lint binary or subcommand (house pattern: wherever
   the existing ticket lint lives) that, given a ticket file and a base
   commit, verifies every cited seam resolves at that commit via
   `git show base:path` — never the working tree.
3. Wire it into the existing ticket-lint entry point so operators and
   (post-unfreeze) the planning gate run it automatically when the
   section is present. Tickets without the section pass unchanged
   (opt-in, same rollout posture as MAMBO-3-55).
4. Backfill `Cited seams:` on ONE existing ticket as the worked example:
   MAMBO-3-46 §0.11's seams, verified against current main.

## Non-goals

- No semantic/type checking, no rust-analyzer integration — existence
  and name-match only. Boring and fast beats precise and fragile.
- No enforcement on legacy tickets without the section.
- No planning-plane prompt changes in this ticket.

## Acceptance criteria

1. Lint passes on a ticket whose cited seams all exist at the pinned
   base; fails naming the exact missing path/symbol otherwise (unit
   tests for both, plus the file-exists-but-symbol-missing case).
2. Citations are checked against the base COMMIT, not the working tree
   (test: symbol present in tree but absent at base fails).
3. Ticket without the section is a no-op pass.
4. The MAMBO-3-46 backfill passes against main.
5. Existing ticket-lint behavior is unchanged for all other rules.

## Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green.

## Commit

Exactly one commit: `MAMBO-3-57: seam-citation lint for ticket-cited
code at pinned base`. No trailers.
