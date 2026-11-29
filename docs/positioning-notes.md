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

**A coding agent is a power tool. SALSA is the factory that operates
power tools.**

A harness makes *one agent session* productive, with a human driving.
SALSA is the system of record *around* sessions — and critically, it is
**not competing with harnesses, it consumes them**. The builder stage
can literally be any coding agent under the hood. Asking "why not just
use a coding agent?" is like asking "why would I need CI when I have a
compiler?"

## Differentiator table

| Agent harness | SALSA |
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
