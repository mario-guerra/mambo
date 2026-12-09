# SALSA-3-26 — Merge-policy engine: evidence-gated autonomous merge

**Sprint:** 3 / W2 · **Priority:** P0 · **Effort:** L · **Status:**
MERGED (10b4361, 2026-12-08; exit note
`docs/reports/phase-3/SALSA-3-26-exit-note.md`)

**Depends on:** SALSA-3-24 (plan execution closure — the loop whose
published results this engine merges; MERGED), ADR-0011 (Accepted,
operator-ratified 2026-11-30), ADR-0010 (local-first publication).
Touches `crates/**` (new policy-engine crate or module, a merge verb,
revert automation, alerter tripwire), `config/` or `docs/policies/`
(the evidence-bar file — exact home is a discovery decision; note
`docs/policies/*` is locked, so if discovery selects it, the bar file
ships via operator-committed content, not a builder write),
`docs/reports/phase-3/`, `docs/operations/`.

**Spec basis:** ADR-0011 decisions 1–8 (binding); frozen
`docs/policies/risk-tiers.md` (`risk-tiers.v0` — the policy the engine
executes; this ticket changes no policy); gap ledger #33; SCOPE.md
Amendment A4 item 3; operator rulings 2026-11-29/30 (merge criteria
are operator-defined, bar scales with blast radius and reversibility;
auto-merge non-goal overridden).

## 1. Why

Every merge in factory history was performed by a human. SALSA-3-24
removed the architect from dispatch; this ticket removes the architect
from merge for changes whose evidence meets an operator-authored bar.
The policy already exists and is frozen (`risk-tiers.v0`); what is
missing is the engine: a deterministic code path that evaluates a
publication's evidence against the policy, records a verdict on the
chain, and performs or withholds the merge. Without it the operator
remains a per-diff bottleneck and the factory is a harness (gap #33).

## 2. Required change

1. **Deterministic evaluator** (ADR-0011 §1): input = published
   verified result tree + its evidence envelope chain + request-
   envelope risk tier + operator-authored bar configuration; output =
   `merge | sample-merge | hold-for-human {named unmet predicates}`,
   chain-recorded with input digests **before** any git operation.
   Zero model invocations. Same inputs ⇒ same verdict, covered by
   test.
2. **Declarative evidence bars** (ADR-0011 §2): a versioned,
   operator-authored file naming required evidence predicates and
   ratchet state per (workflow type × tier). Discovery decides the
   exact home and format. The engine evaluates predicates against
   envelope facts only — it never re-derives facts from a working
   tree.
3. **Path-based tier recomputation at merge** (ADR-0011 §3): recompute
   the tier from the result tree's actual changed paths and take the
   max with the envelope tier; `.lockedfiles` drift ⇒ T3 at merge
   regardless of intake classification.
4. **Merge as a factory act** (ADR-0011 §4): on `merge`/`sample-merge`
   the engine merges the published branch via the existing publication
   seams (local git for `local`), records the merge SHA on the chain,
   and emits the redeploy obligation for affected services as evidence
   (gap #34). `hold-for-human` parks in the existing escalation/
   ratification queue with named unmet predicates; the human decision
   consumes a digest-bound approval.
5. **Computed ratchet** (ADR-0011 §5): trailing-30 track-record state
   derived from the chain on every evaluation; no mutable ratchet
   table. The engine reports promotion eligibility; it never
   self-promotes. Demotion is automatic on the next evaluation.
6. **Revert automation precedes autonomy** (ADR-0011 §6): ship
   automated revert of a factory-merged commit for the factory's own
   repo class, with a gated test proving it. The evaluator refuses
   `merge`/`sample-merge` for any tier whose revert path is absent or
   failing its test.
7. **Mechanical sampling floor** (ADR-0011 §7): ≥10 % of
   `sample-merge` outcomes per (workflow type × tier) queued for
   post-hoc review via the existing escalation/approval seams;
   sampled verdicts chain-recorded as labeled data.
8. **Honest initial posture** (ADR-0011 §8): under the n=1 bound,
   T2+ never exceeds `sample-merge`; no tier merges autonomously until
   revert automation passes and the trailing window justifies it. The
   engine's shipped default bars must encode exactly this posture.
9. **Tripwire** : an alerter check over merge-verdict outcomes (e.g.
   a revert following an autonomous merge, or verdict/chain
   inconsistency) — additive, no changes to existing checks.
10. **Operator runbook** in `docs/operations/`: authoring/changing
    bars, reading verdicts, the sampled-review queue, revert
    procedure, demotion semantics, kill-switch interaction
    (SALSA-3-03 halts the engine with everything else).

## 3. Acceptance criteria

1. [ ] Evaluator verdict for a fixed evidence fixture is
   deterministic and chain-recorded before git ops (test proves
   both ordering and reproducibility).
2. [ ] Operator-authored bar file exists, is versioned, and drives
   the evaluator (changing the bar changes the verdict in test; no
   code change required to change a bar).
3. [ ] Tier is recomputed from actual result-tree paths at merge; a
   fixture whose actual paths touch a `.lockedfiles` glob evaluates
   T3/`hold-for-human` regardless of envelope tier.
4. [ ] Revert automation: a gated test merges a published fixture
   branch, reverts it through the shipped automation, and proves a
   clean chain + working tree afterward.
5. [ ] A `hold-for-human` verdict parks with named unmet predicates
   and is releasable only by a digest-bound approval.
6. [ ] Sampling floor: across a fixture population, ≥10 % of
   `sample-merge` verdicts enter the review queue; queue entries are
   chain-recorded.
7. [ ] Live acceptance (operator-owned): the engine evaluates and
   autonomously merges at least one real published T0/T1 factory
   result under the shipped bars, with the verdict, merge SHA, and
   redeploy obligation visible on the chain, and `salsa verify-chain`
   clean afterward.
8. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test
   --workspace`, AJV suite from `contracts/tests`; exit note in
   `docs/reports/phase-3/`.

## 4. Out of scope

- Any edit to `docs/policies/risk-tiers.md` or any other locked path
  (tier promotion and bar aggressiveness changes are operator T3 acts,
  not engine features).
- Model-evaluated merge decisions in any form.
- The `github` publication target's App-based merge path (engine must
  be target-pluggable, but only the `local` target ships live here).
- Intake/GitHub-issue poller (W2 item 4, separate ticket).
- Self-promotion of ratchet state; multi-operator review routing.

## 5. Permitted new dependencies

None. (If discovery finds a bar-file format genuinely requiring a new
parser dependency, that is an escalation, not a judgment call.)
