# The scaling model: cells, queues, and federated trust

**Status:** architecture position paper (2026-12-04). Not an ADR: it
commits to a shape, not an implementation. Binding context:
[reference-architecture.md](reference-architecture.md), ADR-0005
(execution planes), ADR-0010 (deployment topology), ADR-0011 (merge
policy), the enterprise gap ledger (#84–#86), and tickets MAMBO-5-08/09
(operator MCP surface).

## 0. The reframe: MAMBO scales by runs, not by developers

Developers never collaborate *inside* MAMBO. They do three things at
its boundary: submit tickets, consume evidence, and disposition
escalations. Headcount is therefore a multiplier on three loads — run
concurrency, escalation volume, and integration pressure on shared
trunks — and the scaling story is the story of those three curves.

The thesis is the reason the story is good: **untrusted agents,
governed by policy and evidence**. Every participant, human or model,
is already a named principal whose actions land on a hash-chained
record. A system designed so that *trust is earned by evidence per
change* does not need to be redesigned when the number of
trust-earning participants grows; it needs policy that names them,
budgets that meter them, and queues that order them. Human review
attention is the one resource that cannot be hired linearly, and it is
exactly the resource MAMBO spends by policy instead of by default.

## 1. What breaks first, honestly

In the order the bottlenecks bite as N grows:

1. **Manual integration.** Today the operator merges publish branches
   by hand, and gap #86 proved that even at N=1 a stale pin can poison
   a run. First real engineering work at N>1.
2. **The escalation desk.** One human cannot disposition dozens of
   escalations a day. Fixable with routing, track record, and agent
   triage — not with architecture.
3. **The global evidence sequence.** The hash chain is one serialized
   append stream. Records land only at stage boundaries, so dozens of
   concurrent runs are fine; thousands are not. This ceiling defines
   the scale-out unit (the cell, §3).
4. **Model-provider quotas.** At ~50 concurrent runs the constraint is
   tokens per minute, not CPU. Admission must become quota-aware.
5. **The single budget ledger.** One daily ceiling for everyone stops
   making sense the day there are two of you.

## 2. N = 2–10: a team. Policy changes, not architecture

1. **Principals become plural.** Evidence already records who acted.
   Policy grows per-principal verb tiers (the MAMBO-5-09 shape) and
   **separation of duties**: above a risk tier, the submitter of a run
   cannot be its escalation approver. This is configuration, not a
   feature.
2. **Budgets get owners.** The global daily ceiling becomes
   per-principal and per-team ledgers. The attribution store already
   meters every model call per request; this is rollup accounting.
3. **Integration becomes a merge queue.** The established pattern
   (Bors, Zuul, GitHub merge queue): accepted publications enter a
   queue, the deterministic test gate re-runs at the speculative
   merged tip, and the factory merges itself when the gate is green at
   that tip. MAMBO is unusually well positioned because a merge queue
   is only as strong as its deterministic gate, and hardening that
   gate (SALSA-3-43's user-boundary stage, the declaration pre-checks)
   is already the program of record. The queue also structurally
   eliminates the gap #86 class: nothing is admitted against a base
   the gate has not just proven green.

## 3. N = 10–100: an org. Cells and a fleet plane

1. **The cell is the scale-out unit.** One factory instance per team
   or product, like fabrication lines: its own evidence chain, its own
   Postgres, its own budget ledger, its own blast radius, its own
   kill switch. Scaling out is provisioning another cell, never
   sharding a mega-tenant. This preserves the single-tenant security
   posture (ADR-0010) that makes the system adoptable in the first
   place, and it keeps every chain's gapless-append invariant cheap.
2. **A thin fleet plane above the cells.** Read-only evidence
   aggregation (the fleet dashboard), policy distribution (org
   baseline flowing down, §4), and track-record aggregation. The fleet
   plane holds no write authority over any cell; a compromised fleet
   plane can misreport, never merge.
3. **The escalation desk becomes a routing fabric.** Escalations route
   to code owners rather than a central operator; track-record-scaled
   autonomy (the policy engine's existing design intent) raises the
   floor so fewer things escalate at all; and the operator MCP surface
   (MAMBO-5-08/09) lets agent triage absorb the mechanical 80% while
   humans hold the confirm-token tier. The human-sampling floor stays
   as a percentage and keeps feeding evaluation datasets.
4. **Quota-aware admission.** Routing already abstracts providers
   (routing.v2); admission adds fleet-level token-rate accounting so a
   run queues rather than starts slow.

## 4. N = 100s+: an enterprise platform

MAMBO becomes an internal product with a platform team:

- **Golden-path cell provisioning:** a new team gets a cell the way
  they get a repo today.
- **Policy inheritance:** org baseline, business-unit overlay, team
  overlay; a team may tighten, never loosen, inherited policy.
- **Enterprise identity:** principals bind to SSO/OIDC identities;
  `operator-agent/*` principals bind to workload identities. The
  evidence chain is unchanged — it always recorded principals.
- **Chargeback for free:** cost-per-accepted-outcome per team falls
  straight out of the attribution store.
- **The sleeper: compliance.** At this scale the evidence store stops
  being a debugging aid and becomes the audit substrate — a
  tamper-evident, per-change record of what ran, what was checked,
  what it cost, and who or what approved it. That record is the
  difference between a regulated organization piloting agentic
  development and actually deploying it.

## 5. What never changes

- The thesis. Every added principal, human or agent, arrives untrusted
  and earns autonomy through evidence.
- Fail-closed posture: doubt or risk spikes stop the line; scale never
  buys a bypass.
- The human-sampling floor: a percentage of merges always gets human
  eyes, at every N, feeding the evaluation datasets that justify every
  autonomy increase.
- Blast radius × reversibility as the evidence bar: more teams change
  the number of bars, not the function.

## 6. Sequencing

Only one near-term engineering commitment falls out of this model: the
**merge queue**, because it is also the correct systemic fix for the
gap #86 class at N=1. Everything else here is policy shape and, until
there is a second operator, deliberately unbuilt. Scaling collateral
before scaling demand is how platforms die; the model exists so the
first real team to arrive changes configuration, not architecture.
