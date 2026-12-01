# ADR-0011: Merge-policy engine — evidence-gated autonomous merge

**Status:** Accepted (operator-ratified 2026-11-30, as written —
including the n=1 honesty bound: T2 caps at sample-merge until
non-operator acceptance signals exist) · **Date:**
2026-11-30 (file created under explicit operator T3 authorization
granted with SCOPE.md Amendment A4 — `docs/architecture/adr/*` is
locked; the operator overrode the Phase 3 "auto-merge" non-goal the
same day) · **Owner:** Mario Guerra
**Corpus traceability:** `docs/policies/risk-tiers.md` (the frozen
`risk-tiers.v0` policy this engine executes), SF-DEC-009, operator
ruling 2026-11-29 ("the operator defines the criteria under which
SALSA merges a change itself; the evidence bar scales with blast
radius and reversibility"), enterprise gap ledger #33, SCOPE.md
Amendment A4 item 3, ADR-0010 (local-first publication).

## Context

Every merge in the factory's history was performed by a human after
manual review. That was correct scaffolding while the review stages
were unproven, but it makes the human a per-diff bottleneck and the
factory a harness (gap #33). The operator's ruling is explicit: if a
human must review every change, the factory is not autonomous; the
evidence bar must scale with blast radius and reversibility.

Crucially, **the policy already exists and is frozen**:
`risk-tiers.v0` defines merge approval as a *computed output* —
"approval requirements are computed by policy as a function of risk
tier × measured track record" — with tier definitions, an autonomy
ratchet with objective promotion/demotion rules, chain-verification
and evaluator-independence preconditions, an objective acceptance
basis, a 10 % post-hoc sampling floor, an n=1 honesty bound, and a
reversibility precondition. What does not exist is the **engine**: the
code path that evaluates the policy against a publication's evidence
and performs (or withholds) the merge, recording the decision on the
chain. This ADR decides the shape of that engine. It changes no
policy; where the operator later chooses to amend `risk-tiers.v0`,
that is a separate T3 act against that file.

## Decision

1. **The policy engine is a deterministic evaluator over evidence.**
   Input: a published, verified result tree (ADR-0010 `local` target
   or `github` target), its full evidence envelope chain, the request
   envelope's risk tier (floor, possibly raised mid-flight), and the
   operator-authored policy configuration. Output: a **merge verdict**
   — `merge | sample-merge | hold-for-human {named reasons}` — that is
   itself evidence (chain-recorded with the inputs' digests) before
   any git operation happens. The evaluator contains no model
   invocations: autonomy decisions are deterministic or they are not
   auditable.
2. **Evidence bars are declarative, operator-authored configuration**,
   versioned in the repo (a policy file under `docs/policies/` or
   `config/` — the ticket's discovery decides the exact home and
   format; `docs/policies/*` is T3 either way). A bar names, per
   (workflow type × tier), the required evidence predicates — e.g.
   deterministic verify verdicts present and green, adversarial-review
   GO from a model set disjoint from the producer's, tests-pass stage
   evidence, dry-run/rehearsal proof for deploy-adjacent paths,
   declared-vs-actual path agreement, budget compliance — and the
   ratchet state required (mandatory / sampled / auto). The engine
   evaluates predicates against the envelope; it never re-derives
   facts from the working tree.
3. **The tier classifier is deterministic and path-based**, exactly as
   `risk-tiers.v0` defines: declared paths set the floor at intake;
   actual changed paths (from the result tree) may only raise. The
   engine recomputes the tier from the *result tree's actual paths* at
   merge time and takes the max with the envelope tier — a change that
   drifted into `.lockedfiles` territory mid-flight is T3 at merge no
   matter what intake classified.
4. **Merge is a factory act with the factory's identity.** When the
   verdict is `merge` (or `sample-merge`), the engine performs the
   fast-forward/no-ff merge of the published branch via the existing
   publication seams (local git for the `local` target; the GitHub App
   for `github`), records the merge commit SHA on the chain, and — per
   gap #34's lesson — emits the redeploy obligation for affected
   services as evidence. `hold-for-human` parks the publication in the
   existing escalation/ratification queue with the named unmet
   predicates; the human decision consumes a digest-bound approval,
   same as plan ratification.
5. **The ratchet is computed, not configured.** Track-record state
   (trailing-30 window per workflow type × tier, acceptance basis,
   promotion eligibility, demotion triggers) is derived from the
   evidence chain on every evaluation — no mutable ratchet table that
   can drift from the chain. Promotion remains a human-confirmed T3
   policy edit per `risk-tiers.v0`; the engine *reports* eligibility,
   it never self-promotes. Demotion is automatic and takes effect on
   the next evaluation.
6. **Reversibility precedes autonomy — enforced, not assumed.** The
   engine refuses `merge`/`sample-merge` verdicts for any tier whose
   automated revert path does not exist and pass its test
   (`risk-tiers.v0` reversibility precondition). The merge-policy
   ticket therefore ships revert automation for the factory's own
   repo class — revert of a factory-merged commit, gated test proving
   it — as a hard dependency of the first autonomous merge.
7. **Sampling floor is mechanical.** At least 10 % of
   `sample-merge` outcomes per (workflow type × tier) are queued for
   post-hoc human review; the queue and verdict recording reuse the
   existing escalation/approval seams; sampled verdicts are
   chain-recorded as labeled data (SF-CON-008).
8. **Honest initial posture.** Under the n=1 honesty bound, T2+
   cannot exceed sampled review, and no tier merges autonomously
   until its revert automation and the trailing window justify it.
   Concretely: the first merges this engine performs unattended will
   be T0/T1 with tripwires, while T2 (production source — most
   factory tickets) reaches `sample-merge` only after a real
   trailing-30 record through the execution loop (SALSA-3-24). The
   engine ships before the track record exists — that is the point:
   the record accumulates against the engine's own chain-recorded
   verdicts, not against retrospective claims.

## Consequences

- The operator stops being the merge gate for changes whose evidence
  meets an operator-authored bar; the operator's authority moves from
  per-diff review to policy authorship and sampled audit — the
  enterprise CAB-by-exception shape (gap #33's enterprise mapping).
- Every autonomous merge is explainable from the chain alone: which
  bar applied, which predicates passed, what the ratchet state was,
  who (nobody) was consulted — the same evidentiary standard as every
  other factory act.
- A new failure class appears: wrong policy. Mitigations are the
  sampling floor, automatic demotion, tripwires (alerter checks over
  merge outcomes), the kill switch (SALSA-3-03) which halts the
  engine with everything else, and revert automation as a
  precondition rather than a promise.
- The D4 carve-out's second half closes: SALSA-3-24 removes the
  architect from dispatch, this engine removes the architect from
  merge. What remains human: ticket authorship/ratification (scope
  authority), gated-member GO approvals, T3 changes, escalations,
  sampled audits, and policy evolution.
- GitHub branch protection cannot express per-tier review, so for the
  `github` target the engine's enforcement supersedes GitHub's
  (ADR-0004 bypass trust shift, accepted by the operator in
  ratifying this ADR). For the default `local` target (ADR-0010) the
  question does not arise: the factory's remote is the enforcement
  point.

## Alternatives considered

- **Keep human merge, speed up review** (status quo plus): rejected by
  operator ruling — it caps throughput at human attention and is
  indistinguishable from a harness.
- **Model-evaluated merge decisions** (an LLM judges readiness):
  rejected — merge authority must be deterministic, auditable, and
  reproducible from the chain; model judgment already exists upstream
  as *evidence* (adversarial review, happy gate), not authority.
- **Unconditional auto-merge on green CI**: rejected — ignores blast
  radius, reversibility, and track record; exactly the anti-pattern
  `risk-tiers.v0` §3.19 names ("removing humans before independent
  signals and rollback are credible").
- **Per-repo GitHub rulesets as the engine**: rejected — cannot
  express tiers, ratchets, or evidence predicates; and the default
  publication target is local (ADR-0010).
