# Agent instructions — SALSA

You are executing **one assigned work item** in this repository. Your
assignment — ticket text, scope, deliverable paths, and required commit
subject format — is supplied by the factory as stage input (or told to you
directly). **The supplied ticket is authoritative** for what you build and
where deliverables go. Do not start, continue, or prepare work for any
other ticket.

## Permanent invariants (apply to every assignment)

1. `.lockedfiles` — globs you must never create, modify, or delete.
2. Schemas, ADRs, and policies are frozen; code conforms to them, never
   the reverse. If your ticket appears to require changing a locked file:
   **STOP**, record the exact conflict in the escalation path your ticket
   names, and end your run. Do not interpret, do not work around.
3. New dependencies: only those your ticket's "Permitted new dependencies"
   section names. Anything else = escalate.
4. Done means: `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` all green from `crates/`, plus
   your ticket's Validation section.
5. Exactly one commit, subject format as your ticket specifies. **Never add
   `Co-authored-by` or any other trailer.** Never commit `research/` or
   `.tmp/`.
6. Read only the spec documents your ticket cites; tickets are
   self-contained on purpose.

## When you finish

State which acceptance criteria are met (all must be), paste the DoD
command results, and stop. Do not pick up other work.
