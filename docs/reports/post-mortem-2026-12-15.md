# Post-mortem: MAMBO as a production software factory (2026-12-15)

**Status:** draft for operator review. Written after the operator halted the
pipeline mid-program (MAMBO-69249, member -03 retake in flight).

**Question answered here:** the factory was halted because "there are
fundamental issues with the implementation and I don't know what they are."
This document identifies them, separates fundamental architecture problems
from incidental bugs, and quantifies both from the evidence chain itself.

---

## 1. The quantitative record

All numbers below are derived from the hash-chained evidence store
(823 records, 2026-11-30 → 2026-12-15) and the program ledger. They are
reproducible with SQL against `evidence_records`.

### Whole project (15 days, 823 evidence records)

| Metric | Value |
|---|---|
| Takes dispatched (harness-assigned builds) | 67 |
| Merges performed | 7 |
| Take → merged-code conversion | **~10%** |
| Outcome statuses across the chain | 209 escalated, 161 rejected, 172 accepted, 12 abandoned |
| Records that exist to handle failure (escalations, parks, dispositions, retries) | ≈ half the chain |

### The final program era (MAMBO-69249, 30.9 h wall clock)

| Metric | Value |
|---|---|
| Members ratified | 9 (ratified envelope $150) |
| Takes dispatched | 15 |
| Takes accepted | 5 (**33%**) |
| Publications merged | 5 (members -01, -02; -03 sub-tickets 1–2; -04 sub-ticket 1) |
| Product completed | roughly one third |
| Spend at halt | **$232.78** against the $150 ratified envelope |
| Program-dispatch parks requiring operator disposition | 15 |
| Review escalations | 8 (7 of them `review-hold-exhaustion`) |
| Product-clarification escalations (spec ambiguity bounced to a human) | 4 |
| Merge verdicts ending `hold-for-human` | 10 of 19 |

### Where the wall clock went

Active build time per sub-ticket was consistently **1.5–2.5 h** — the
builds were never slow. The era's 30.9 h decomposes into roughly 8 h of
records being appended and **~23 h of dead air**: intervals where nothing
advanced because a park, a wedged merge, a drift hold, or an exhausted
retry was waiting for an operator or for automation that didn't exist yet.
The factory's throughput ceiling was not model capability; it was the
latency of its own escalation loops.

---

## 2. Failure taxonomy

The 30 ledgered gaps from this run (gaps #86–#115 in
`docs/enterprise-gap-ledger.md`) and the evidence chain reduce to six
**fundamental** failure modes and a residue of incidental bugs.

### Fundamental (architectural — these will recur in any re-run)

**F1. Decomposition destroys integration context.**
Sub-tickets build capabilities in isolation; no take owns the seams
between them. The terminal escalation of this run is the canonical case:
member -03 sub-ticket 3 built the authenticated session-recovery
machinery *correctly* and shipped it *unwired* — the production page
renders the capture component without a `sessionId`, so the capability is
dead code (`production-reconciliation-unwired`, blocking). This is the
same genre as gap #98 ("green gates, dead product: every live seam failed
on first contact") from the first product attempt nine days earlier. The
factory has now produced this defect class in both programs it ran.
Related: gap #111 — the ratified DAG encodes *narrative* dependencies,
not interface couplings, because the planner LLM declares independence it
cannot verify, and nothing downstream checks it.

**F2. Cross-context review loops do not converge.**
7 of 8 review escalations were `review-hold-exhaustion`: the reviewer
found a real defect, the fix loop ran up to 3 times, and a fresh-context
fixer acting on a forwarded findings artifact failed to close it.
Forwarding findings between amnesiac contexts is not the same as one
agent holding the whole picture (gaps #102, #104). Review quality was
*not* the problem — in every case we audited, the blocking finding was a
genuine defect. The factory can detect; it cannot reliably correct.

**F3. Every control loop terminates in a human, and parks are the
default outcome.**
15 dispatch parks, 10 of 19 merge verdicts held for a human, a frozen
budget envelope with no raise path (gap #109), strictly serial member
dispatch (gap #105), and no autonomous merge-perform (gap #113). Each
individually is defensible governance; composed, they mean the pipeline
stalls whenever the operator sleeps. We automated three of these loops
*during* the run (auto re-arm, auto-merge, auto-grant) and throughput
visibly improved — which proves the stalls were structural, not
incidental.

**F4. The merge predicates are mis-specified for the work the factory
actually does.**
`path-agreement` was structurally unmet on effectively every take because
member plans declare ticket-document paths, not deliverable paths
(gap #106). Every T0/T1 take was therefore tier-raised to T2 and every
merge became a human decision. A governance gate that fires on 100% of
traffic is not a gate; it is a queue.

**F5. Spec-freeze absolutism converts ambiguity into stop-the-line
events.**
4 product-clarification escalations parked members over questions
("what is the complete definition of INV-1?") that a colocated human — or
an agent trusted to make a bounded judgment call — would resolve in
minutes. The frozen-spec invariant is correct for enterprise audit; it is
wrong as the *only* path, because planner LLMs reliably produce specs with
gaps (gap #99: the planner invented an unratified spend ceiling).

**F6. The gates measure process compliance, not product function.**
First-pass yield was ~8% in the first program (gap #97) and ~33% in this
one, yet the merged code still contained an unwired production path until
review #3 of the final sub-ticket caught it. Deterministic gates (fmt,
clippy, tests) and review gates all passed stages whose *composition*
did not work. Nothing in the pipeline ever starts the product and uses
it. (Playwright end-to-end checks were authorized mid-run — Ruling #1 —
precisely because of this hole.)

### Incidental (real bugs, found and fixed during the run)

These cost wall-clock but do not indict the architecture; each is fixed
and ledgered: engine main-loop wedge on a vanished container (#107),
in-doubt recovery after restart between completion and durable record
(#108), review transcripts capturing stdout only (#95), stage-proxy
readiness race (#100), harness model-switch killing the agent (#103),
dependency re-fetch on every sandbox build (#112), base drift from
operator commits mid-take (#114), dashboard hiding the live program
(#115).

The distinction matters: the incidental list is shrinking and would not
recur. The fundamental list recurred across both programs and would
dominate a third run too.

---

## 3. The honest comparison with the SOLO protocol

The operator's hypothesis — "I could have built this much more quickly
with SOLO" — is correct for this product, and the evidence chain explains
why. SOLO is one trusted agent with full product context and a human in a
tight loop. MAMBO is many amnesiac agents with fragment context and a
human at the end of every escalation queue.

| Dimension | SOLO | MAMBO (observed) |
|---|---|---|
| Integration context | One agent holds the whole product | Nobody owns the seams (F1) |
| Defect correction | Same context that built it fixes it | Fresh context + findings artifact; 7/8 loops failed to converge (F2) |
| Ambiguity resolution | Ask the human, minutes | Park the member, hours (F5) |
| Unit of ceremony | One session | Every fragment pays full admission/review/merge ceremony |
| Cost for ~⅓ of this product | — | $232.78 + ~31 h wall |
| Audit trail | Chat history | Non-repudiable hash chain (MAMBO wins, decisively) |
| Scales beyond one trusted operator | No | Yes — this is the entire point |

The correct conclusion is **not** "MAMBO is wrong"; it is that MAMBO's
ceremony is priced for enterprise-scale trust boundaries and was applied
at solo scale, so we paid full ceremony cost for near-zero ceremony
benefit. The evidence chain, the review gate's zero false-accepts, and
the budget governance all worked exactly as designed. What failed is the
assumption that *micro-decomposed, context-free builds* are the right
unit of work for LLM agents. They are not — at any scale.

---

## 4. What is worth keeping (validated by the run)

1. **The evidence chain.** Every claim in this post-mortem is backed by a
   seq number. No enterprise pitch survives without this.
2. **The adversarial review gate.** It never wrongly accepted. Every
   blocking finding we audited was a real defect, including two that
   would have shipped broken production paths.
3. **Hermetic sandboxed execution** and the plane-A/plane-B split.
4. **Budget envelopes and grants as governance primitives** (the raise
   path was missing, not the concept).
5. **The gap ledger discipline itself** — 115 ledgered gaps from running
   real workloads is the most defensible enterprise artifact this project
   has produced.

---

## 5. Recommendation

Rebuild the execution core around **coherent build sessions** —
SOLO-protocol-shaped work units where one agent session owns a whole
feature (or the whole product, at this scale) end to end, including
integration — and keep MAMBO's governance shell around each session:
evidence chain, adversarial review at the session boundary, budget
envelope, sandboxed execution, human escalation only at genuinely
irreversible decisions (merge to protected trunk, budget ceiling, spec
change).

Concretely, a v2 would change:

- **Unit of work:** feature-level session, not sub-ticket fragment (kills
  F1, most of F2).
- **Fix loop:** the session that built the code fixes it, same context,
  review findings injected mid-session (kills remaining F2).
- **Clarification lane:** bounded-judgment rule — agent may resolve spec
  ambiguity below a declared blast radius, recording the interpretation
  as evidence for ratification instead of parking (defuses F5 without
  breaking audit).
- **Merge predicates:** derived from the session's declared deliverable
  surface, not plan documents (kills F4).
- **A function gate:** the pipeline must boot the product and exercise
  its seams (Playwright or equivalent) before any merge verdict (closes
  F6).
- **Autonomy defaults:** the three loops we automated mid-run (re-arm,
  merge-perform, pre-approved grants) become engine behavior, not
  operator shell scripts (closes F3).

The collateral story also inverts: instead of "we built a factory and it
works," the stronger — and true — narrative is "we built the factory,
ran real workloads through it, captured 115 evidenced failure modes most
teams only discover in production, and redesigned the execution core from
that evidence." That is the artifact an enterprise buyer actually needs.

---

*Sources: `evidence_records` (seqs 1–819), `docs/enterprise-gap-ledger.md`
(gaps #86–#115), `docs/operations/operator-rulings.md` (rulings #1–#3),
program ledger MAMBO-69249.*
