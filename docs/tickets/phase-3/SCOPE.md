# Phase 3 scope — Operator & User Experience (RATIFIED)

**Status: RATIFIED 2026-11-29 by operator/mario-guerra — W1–W4 in
scope, W5 (conversational intake) CUT.** Authored 2026-11-20 as
forward-looking scope; ratified after the Phase 2 exit dogfood
converged (SALSA-2-15, draft PR #1 merged). Build order: W1 → W3
(runs index first) → W2 → W4. W5 is removed from Phase 3 entirely;
revisiting it requires a new scope amendment.

## Mission

Phase 1 proved the factory can plan under supervision; Phase 2 proves it
can build under supervision. Phase 3 makes the factory **usable by
someone who did not build it**: a product engineer should be able to
draft a work request, submit it, follow its progress, and review its
output without reading the architecture docs or touching a shell script.

The deliverable is not features; it is a complete, documented,
demonstrable user journey: *request → plan → ratify → build → draft PR →
review*, operable end-to-end through supported front doors.

## Why this is the right next phase

The reference architecture names "CLI / ticket / chat" as entry points
and intake as "entry-point adapters," but after Phase 2 only the CLI
adapter exists. The enterprise story this project demonstrates —
governed autonomy as a platform — is incomplete while the only user is
the operator who built it. Phase 3 closes the gap between "working
factory" and "platform someone else could adopt."

## Candidate workstreams (to be decomposed into tickets at ratification)

### W1 — Ticket specification as a contract

The ticket format is currently tribal knowledge encoded by example in
`docs/tickets/phase-2/` and prose in
`docs/operations/submitting-work.md`. W1 makes it a contract:

- a normative ticket template (required sections, ordering, status
  vocabulary) checked by a deterministic lint (`salsa ticket lint`);
- intake rejects a `plan` request whose ticket fails the lint, with
  actionable errors — the same fail-closed posture the request envelope
  already has;
- the verified-claims and single-amendment rules become checkable where
  mechanically possible (citation presence, amendment count).

### W2 — GitHub-issue intake

The first non-CLI front door, chosen because it meets users where work
already lives:

- labeling an issue (e.g. `salsa:plan`) submits it: an intake adapter
  normalizes issue + linked ticket file into a `request-envelope`
  instance — F1 unchanged, one new adapter;
- the factory reports status back on the issue (accepted / planning /
  awaiting ratification / building / draft PR opened), idempotently,
  using the same deterministic-marker reconciliation discipline as PR
  mutations (ADR-0001);
- authority model: the GitHub App identity from SALSA-2-13; the issue
  author becomes the recorded requester principal, which requires W4.

### W3 — Operator dashboard (read-only first)

Fleet-level visibility across requests, built strictly over existing
stores (evidence chain, artifacts, approvals) with zero new write paths.

**Operator requirement (2026-11-29, post-SALSA-2-15):** every evidence
verb today takes a request ID as input, but nothing surfaces request IDs
to the operator — discovery currently requires raw psql against
`evidence_records`. The dashboard's first deliverable is therefore a
**browsable runs index**: all requests with ID, type, ticket, current
status, and timestamps, no prior knowledge required, each row a
drill-down into the full run detail below.

- per-request timeline: stages, verdicts, defects, spend, artifacts;
- queue views: awaiting ratification, escalated, in flight, terminal;
- spend roll-ups per ticket/phase — the data the operator currently
  extracts with psql by hand;
- explicitly read-only in Phase 3: ratification and escalation rulings
  stay in the CLI, where they are digest-bound and evidence-recorded.

### W4 — Multi-user identity

Extends SALSA-2-06's identity registry from the single-operator model to
per-requester identity: requester principals validated at intake,
authority differentiated by role (requester vs approver vs operator),
and the producer-never-approves invariant enforced across *people*, not
just stages. This is the gate for any real second user.

### W5 — Conversational intake (CUT at ratification, 2026-11-29)

Drafting a ticket interactively ("chat" in the architecture diagram).
Deliberately last and severable: it depends on W1 (a ticket contract to
draft against) and adds the least governance value per unit of effort.
**Cut from Phase 3 at ratification per the section's own severability
clause; not buildable without a new scope amendment.**

## Non-goals (Phase 3 explicitly does not include)

- **Auto-merge.** Merge authority stays human; the ratchet question is
  revisited no earlier than Phase 4 with track-record data.
- **Write actions in the dashboard.** Approvals stay digest-bound in the
  CLI until the dashboard earns an authenticated write path.
- **New workflow types.** `review`, `fix`, `investigate`, `maintenance`
  remain reserved; Phase 3 widens the doors to the existing `plan` and
  `implement` workflows, it does not add workflows.
- **Multi-tenant isolation.** Multi-*user* identity (W4) is in scope;
  separate orgs/tenants with isolated stores are not.

## Exit criterion (sketch)

A person who is not the operator, following only
`docs/operations/submitting-work.md`, drafts a lint-clean ticket, submits
it by labeling a GitHub issue, and — after operator ratification — reviews
the resulting draft PR; every step visible in the dashboard and the whole
journey verifiable by `salsa verify-chain`.

## Dependencies on Phase 2

W1 needs the `salsa plan` verb (2-12). W2 needs the GitHub App identity
(2-13) and execution loop (2-11). W3 needs the CAS (2-03/2-04) and
approvals store (2-05). W4 extends identity (2-06). Phase 3 ratification
therefore follows SALSA-2-15 exit, not the calendar.
