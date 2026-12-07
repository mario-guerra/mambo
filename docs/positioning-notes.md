# Positioning notes — raw input for the W4 one-pager

**Status:** Working notes, not polished collateral. Captured 2026-11-29
from an operator/architect discussion. A polished positioning one-pager
is a **W4 deliverable**; these notes are its raw material. Do not link
this file from the README or any external-facing material.

## The question to answer crisply

> "Why wouldn't I just use Claude Code?"
> "How is this different from an agent harness? It looks like a harness
> with more steps."

## Elevator answer

**A coding agent is a power tool. MAMBO is the factory that operates
power tools.**

A harness makes *one agent session* productive, with a human driving.
MAMBO is the system of record *around* sessions — and critically, it is
**not competing with harnesses, it consumes them**. The builder stage
can literally be any coding agent under the hood. Asking "why not just
use a coding agent?" is like asking "why would I need CI when I have a
compiler?"

## Differentiator table

| Agent harness | MAMBO |
|---|---|
| Transcript you can scroll | **Hash-chained, tamper-evident evidence store** — every verdict, artifact, and model call is replayable: who approved this, what did it read, what did it produce |
| "Watch your API bill" | **Enforced spend governance** — daily ceiling with atomic reservation ledger, fail-closed (SALSA-3-04) |
| Agent grades its own homework | **Adversarial pipeline** — architect, critique, gates, and verification are *separate stages with separate verdicts*; revise loops exist because the system expects models to be wrong |
| You are the safety system | **Policy-governed autonomy** — risk tiers, T3 human-approval escalations, kill switch (SALSA-3-03); operator-by-exception, not operator-in-the-loop |
| Vendor's product, vendor's models | **Model independence** — models are swappable commodity inputs behind a gateway; the governance layer survives model churn (ADR-0010 three-tier independence) |
| Needs a human driving | **Runs when nobody's watching** — self-sufficient by default, escalates only when policy demands it (operator ruling, 2026-11-29) |

## The enterprise framing

An enterprise's blocker to agentic development was never "can the model
write code." It is:

- Who approved this?
- What did it cost?
- What did it touch?
- How do I audit it?
- How do I turn it off?

Harnesses have no answer to those questions. Those questions **are**
this product.

## Supporting proof points (keep current as phases land)

- Evidence chain: hash-chained records, CAS artifacts, replayable
  pipeline runs (Phase 1–2).
- Guards at the publication seam: deterministic diff/deletion guards
  (3-05), secret + dependency scanning (3-02), injection defense (3-07)
  — all fail-closed, all run before any target mutation.
- Spend ceiling enforced at admission with durable reservation (3-04).
- Kill switch with audited operator identity (3-03).
- Discovery-first planning: the factory refuses to decompose work it
  cannot ground in verified source facts (3-09).
- Local golden path: clone → one secret → compose up → submit → review
  a local branch; zero GitHub, zero vendor lock-in at the publication
  seam (3-08, ADR-0010).
- Self-healing direction: CI-red on main becomes intake for the factory
  to fix itself (gap ledger #32, W2 poller skeleton).
- Ticket contract enforced mechanically: a normative template whose
  every rule is checked by a deterministic, offline linter — the same
  library the intake seam consumes, so malformed work is refused before
  a single model token is spent (3-10, 3-11).
- Durable admission ledger: every admitted request is an append-only
  database row written *before* dispatch — restart-safe, idempotent,
  first-writer-wins; "what entered the factory" is a SQL query, not a
  log grep (3-12).
- Convergence is a promise of publishability: result trees are
  canonicalized and strictly validated at capture with the *same*
  validator the publish path runs, so an unpublishable artifact fails
  the run in seconds, not at ship time days later (3-14).
- The factory's own database is defended from the factory: tests
  physically cannot touch production state (ungated refusal of the
  `factory` database before any connection), and `mambo migrate`
  refuses to run DDL over tables the migration role doesn't own,
  printing the exact corrective statements (3-13, 3-15).

## Proof-by-incident (2026-11-29 session — the strongest material)

These are *lived* demonstrations, not features. Each one is fully
reconstructable from the escalations ledger, the evidence chain, and
git history — which is itself the point.

- **The critique gate refused bad plans — repeatedly.** An
  implementation plan submitted without its discovery report in
  context was held **four consecutive times** by the adversarial
  critique stage ("does not consume the merged discovery report"),
  then escalated fail-closed at $0.68 spent. No human caught this; the
  pipeline did. A harness would have cheerfully built from the
  ungrounded plan. (Run `01a22a1c…`, E-ledger context.)
- **Fail-closed cost $0.00 when context was missing.** A plan request
  whose ticket wasn't in the pinned checkout failed deterministically
  at context-snapshot — before any model was invoked. Zero spend,
  honest `abandoned` outcome in the evidence envelope. (Run
  `01a22a08-c62d…`.)
- **The factory caught its own deployment skew.** Post-merge
  verification (a SQL query against the new admission ledger) exposed
  that deployed service images were two days and nine merges stale —
  "restart ≠ redeploy" (E3-08). The evidence trail, not an outage,
  surfaced it. Rebuilding then exposed a latent startup defect the
  test suite structurally couldn't catch; the fix shipped as an
  ordinary factory ticket with a revert-proof regression test that
  boots the real binary (3-16), and the incident closed with live
  evidence: the next admission durably recorded. Gap #34
  (merge-implies-redeploy) opened from the lesson.
- **Escalations close with evidence, not assertions.** E3-01, E3-06,
  E3-07, E3-08 each ended with a merged remediation ticket plus a
  verifiable artifact: a durable row, a zero-residue assertion, a
  recreated-incident test, a silent preflight pass on the live
  stack. The ledger reads as an audit trail because it is one.
- **Defects became tickets, not hand-fixes.** Under the standing
  ruling (architect never hand-fixes code), every defect found this
  session — including ones blocking deployment — was remediated
  through the same plan → critique → build → verify → merge pipeline
  as feature work. The remediation lane *is* the factory.

## Proof-by-incident (2026-11-30 session — W3 + A4 material)

- **The alerter's first production cycle was a real disaster, and it
  worked.** Within hours of the minimal-alerting service (3-20)
  deploying, a Docker VM reset destroyed every factory store (E3-09).
  The alerter fired `check_failed` for all three checks against the
  destroyed database, deduplicated correctly for 35 minutes of
  recovery work, then recorded `recovered` for all three — the full
  fired → dedup → recovered lifecycle proven by a genuine incident on
  day one, journal preserved as evidence.
- **E3-09 itself is honest collateral**: hash-chaining is
  tamper-evidence, not permanence — the factory's own gap ledger
  (row #36) records that its durability claim was false until
  backup/DR (3-23) shipped. A platform that documents the moment it
  discovered its own guarantee was wrong, then fixes it through its
  own pipeline, is making a different kind of claim than a feature
  list.
- **Discovery gates falsify the architect's tickets — four times
  now.** The discovery-first protocol (A3) produced reports that
  corrected architect-authored text with source evidence: a topology
  constant the architect predicted wrong (3-18), a verdict value the
  ticket named that doesn't exist in the frozen enum (3-22), a
  self-contradictory invariant that would have forbidden the restore
  writes the ticket required (3-23, caught by the critique gate at
  $0.10 before any code), and four contract defects in the
  execution-closure plan including an internally impossible
  commit/evidence ordering (3-24, two critique holds + two
  happy-gate holds). The gates grade the boss's homework and win.
- **The dashboard observed its own construction.** The first run
  fully visible in the 3-19 dashboard was the planning run of the
  ticket that improved the dashboard (3-22) — critique holds rendered
  as collapsed defect disclosures in a UI whose plan those defects
  shaped.
- **The autonomy ratchet was designed before it was needed.** The
  frozen Phase 0 risk-tier policy already contained the merge-autonomy
  machinery (objective acceptance basis, trailing-window promotion,
  automatic demotion, sampling floor, n=1 honesty bound); when the
  operator overrode the auto-merge non-goal (Amendment A4), the ADR
  for the engine (ADR-0011) changed zero policy — architecture that
  anticipated its own loosening.

One-pager framing hook: "Ask your harness for its incident ledger."

## One-pager requirements (W4)

- Single page, polished, external-facing; leads with the elevator
  answer and the differentiator table.
- Audience ordering: curious engineer ("why not my harness?") →
  enterprise platform owner (the five questions) → open-source
  evaluator (golden path in minutes).
- Must cite only merged, demonstrable capabilities — no roadmap
  features presented as shipped.
- Companion blog-post framing may reuse the "factory vs. power tool"
  analogy and the CI-vs-compiler line.
