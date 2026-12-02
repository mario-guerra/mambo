# Phase 3 scope — Operator & User Experience (RATIFIED)

**Status: RATIFIED 2026-11-29 by operator/mario-guerra — W1–W4 in
scope, W5 (conversational intake) CUT.** Authored 2026-11-20 as
forward-looking scope; ratified after the Phase 2 exit dogfood
converged (SALSA-2-15, draft PR #1 merged). Build order: W1 → W3
(runs index first) → W2 → W4. W5 is removed from Phase 3 entirely;
revisiting it requires a new scope amendment.

**Amendment A1 (2026-11-29, operator-approved):** inserts **W0 —
production-hardening sprint** ahead of W1, remediating the Tier-1
blockers of the 2026-11-29 production-readiness audit
(`docs/audit/audit-report-2026-11-29.md`). Build order becomes
**W0 → W1 → W3 → W2 → W4**. Remediation tracking for auditor
re-verification lives in
`docs/audit/remediation-plan-2026-11-29.md`. W3 additionally absorbs
minimal alerting (audit rows 2.12/3.5). Approving A1 grants the T3
exception required for W0-1/W0-2 to add CI workflow files under the
locked path `.github/workflows/*` (precedent: E2-04).

**Amendment A2 (2026-11-29, operator-approved):** deployment topology
is governed by ADR-0010 — operator-owned single-tenant instances,
local compose canonical, poller-first W2 intake, and (per same-day
ADR amendment) a zero-GitHub golden path: the publish verb gains a
`local` default target (W0-8), demoting the GitHub App to the opt-in
`github` target that W2/W4 build on.

**Amendment A3 (2026-11-29, operator-approved):** W1 additionally
includes a **planning-skill ticket**: the architect stage skill must
emit a discovery-first decomposition when a ticket's verification
obligations cannot be met from the context snapshot, instead of
asserting plans that defer verification (the failure mode of
escalations E3-02/E3-03, against the successful SALSA-3-03
counter-example). SALSA-3-04 and SALSA-3-08 are PARKED and re-run as
regression tests of the improved skill; SALSA-3-06 remains serialized
behind SALSA-3-08. The skill edit requires repinning
`skill_ref.content_hash` in `contracts/stages/*.v0.json`. **A3
extension (2026-11-29, operator-approved at SALSA-3-09 authoring):**
the operator grants a T3 exception scoped to **SALSA-3-09 only**,
covering exactly `.agent/workflows/architect.md`,
`.agent/workflows/revise.md` (additive directive text) and the
corresponding `skill_ref.content_hash` repins in
`contracts/stages/architect.v0.json` and
`contracts/stages/revise.v0.json` (precedent: the A1 extension for
SALSA-3-07).

**Amendment A4 (2026-11-30, operator-approved):** W2 is restructured
from a single intake wave into **autonomy closure, ordered by risk**,
and the **"Auto-merge" non-goal is overridden** — policy-governed
merge is now an explicit Phase 3 goal per the operator's ruling
("if we have to wait on a human to review every change then we've
built another harness, not an autonomous software factory"). W2 build
order becomes:

1. **Backup/DR** (gap #36, incident E3-09): scheduled off-host
   `pg_dump` of the factory store plus an alerter backup-staleness
   check. Hash-chaining is tamper-evidence, not permanence; a VM reset
   must never again be able to destroy the only copy of the chain.
2. **Plan execution closure** (gap #35): a converged plan is ratified
   on-chain and consumed by the factory itself — multi-member
   sequencing and discovery/GO gates dispatched through the SALSA-2-11
   execution loop — retiring the D4 architect-subagent carve-out for
   tickets the loop can execute.
3. **Merge-policy engine** (gap #33): declarative, operator-defined
   evidence bars per risk tier (blast radius × reversibility); SALSA
   merges autonomously when a change's evidence meets its tier's bar,
   and escalates to the operator only above-tier. Governed by a new
   ADR authored before the ticket.
4. **GitHub-issue intake poller** — the original W2 content, unchanged
   (poller-first per ADR-0010), now deliberately last so the factory
   can build its own front door autonomously.

**Amendment A5 (2026-12-02, operator-ruled):** the **program layer is
launch feature set**, per the operator's ruling: "It needs to be part
of the launch feature set, or MAMBO is just an interesting toy that is
not truly useful for software development." The ruling further
requires a **PM stage ahead of the architecture stage** ("going
straight to the architect risks building something that is not
product-oriented. There is a pm workflow that can be leveraged" —
`.agent/workflows/pm.md`). Scope: epic intake → PM stage (PRD) →
architecture stage → decomposition into a lint-conformant ticket DAG →
DAG ratification → dependency-aware dispatch → program rollup.
Recorded as gap ledger row #53; designed by ADR-0012 (authored under
this amendment's T3 authorization, the ADR-0011/A4 precedent, status
Proposed pending operator ratification); carried by tickets
SALSA-3-34 … SALSA-3-38, all launch-blocking alongside
SALSA-3-31/3-32.

**A1 extension (2026-11-29, operator-approved at W0 decomposition):**
W0-7's skill directives require editing locked stage-skill files. The
operator grants a T3 exception scoped to **SALSA-3-07 only**, covering
exactly `.agent/workflows/stage-code.md`, `stage-review.md`,
`stage-fix.md` (additive injection-awareness directive text) and the
corresponding `skill_ref.content_hash` repins in
`contracts/stages/*.v0.json`.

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

### W0 — Production-hardening sprint (Amendment A1)

The Phase 2 exit merged a factory-authored PR into a real repository,
which means the audit's Tier-1 gate ("no automated PR touches a real
repo until every row passes") is already in breach. W0 closes the
cheap, high-leverage Tier-1 gaps before any new front door opens, and
fixes the one open defect (E2-22) the merge itself exposed. Strictly
deterministic controls — no new probabilistic stages.

- **W0-1 — Rust CI** (audit 1.14, 3.10): a workflow running
  `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
  warnings`, `cargo test --workspace`, and the ajv contracts suite on
  every PR and push to main. CI becomes the source of truth for the
  DoD instead of the operator's laptop. Touches locked
  `.github/workflows/*` under the A1 T3 exception.
- **W0-2 — Secret and dependency scanning** (1.9, 1.13): gitleaks and
  cargo-deny in CI, and the same checks as deterministic
  publish-admission guards over generated diffs, fail-closed.
- **W0-3 — Kill switch** (1.6): `salsa kill <request-id>` and
  `salsa kill --all`; fences the Restate invocation(s), terminates
  sandboxes, appends a typed evidence record for the kill.
- **W0-4 — Factory-wide daily spend ceiling** (1.5): a global
  daily cap in the model-gateway budget module alongside the existing
  per-request budgets; admission refuses when the ceiling is reached.
- **W0-5 — Deterministic diff guards** (1.15, E2-22): fail-closed
  checks at publish admission — (a) no unexplained file deletions
  relative to the pinned base (the E2-22 fidelity fix, including
  tracked-but-ignored files), (b) no test deletions/weakening without
  a declared, reviewable justification in the change set.
- **W0-6 — Publish dry-run** (1.7): `salsa publish --dry-run` renders
  the branch, PR body, and evidence-envelope comment without touching
  GitHub, so the publish path is rehearsable.
- **W0-7 — Injection defense model** (1.12): documented threat model
  naming the structural defenses (independent adversarial review,
  deterministic gates, sandboxed egress-allowlisted execution,
  human-only merge), provenance labeling of untrusted inputs in stage
  prompts, and injection-awareness directives in the headless stage
  skills. Explicitly does **not** claim scanner-based prevention.
- **W0-8 — Local publication target** (ADR-0010 amendment,
  2026-11-29): the publish verb becomes a two-target abstraction with
  `local` as the default — push the verified result tree to the target
  repository as a new `salsa/<request-id>` branch (never touching the
  working tree or existing branches, fail-closed on collision), with
  the GitHub App demoted to the opt-in `github` target. This is the
  golden path: clone → one model secret → compose up → submit →
  review the branch locally. Placed in W0 because W0-5 and W0-6
  already rework publish admission, and both guards must cover both
  targets from day one.

Exit: every W0 ticket lands DoD-green with its audit rows flipped and
evidence recorded in `docs/audit/remediation-plan-2026-11-29.md`.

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

**Restructured by Amendment A4 (2026-11-30):** this section's intake
content is now W2 item 4, preceded by backup/DR, plan execution
closure, and the merge-policy engine (see A4 above).

The first non-CLI front door, chosen because it meets users where work
already lives. **Deployment stance (Amendment A2, 2026-11-29):**
governed by ADR-0010 — factory instances are operator-owned and
single-tenant, local compose is the canonical deployment, and W2 intake
is **poller-first** (authenticated outbound poll, idempotent by issue
id + event cursor), preserving the factory's zero-inbound-surface
posture so a laptop factory and a cloud factory behave identically.
Webhook delivery with signature verification is an optional
latency upgrade for deployments that already expose a public endpoint;
the poller remains the correctness mechanism. Requesters install
nothing. W2 and the GitHub App it authenticates with are the opt-in
`github` publication target (ADR-0010 as amended); the zero-GitHub
golden path (`local` target, W0-8) is the default and is **not** a
prerequisite for anything in W2:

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

- ~~**Auto-merge.** Merge authority stays human; the ratchet question
  is revisited no earlier than Phase 4 with track-record data.~~
  **Overridden by Amendment A4 (2026-11-30):** policy-governed merge
  under risk-tiered, operator-defined evidence bars is now an explicit
  Phase 3 goal (W2 item 3).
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
