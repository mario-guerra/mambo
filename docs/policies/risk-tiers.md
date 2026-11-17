# Risk tiers and the autonomy ratchet (v0)

**Status:** Active v0 (frozen with the Phase 0 package at critique round 10; envelopes cite it as `risk-tiers.v0`) · **Owner:** Mario Guerra
**Corpus traceability:** SF-DEC-009 (autonomy scales with risk/reversibility), SF-Q-008/009/023, §A ("routine successful paths should not require synchronous human approval forever"), §3.19 anti-patterns ("human approval on every path forever"; "removing humans before independent signals and rollback are credible"), SF-CON-008 (preserve human feedback for evals).

## Design stance

There is **no hardcoded human-in-the-loop step** in any workflow. Approval
requirements are computed by policy as a function of **risk tier × measured
track record**, re-evaluated as evidence accumulates. Two gates exist, and they
are different things:

1. **Happy gate (machine):** a pre-flight confidence audit executed by a model
   **independent of the planner** — the generator never grades itself as the
   only evaluator. In v1 independence means the machine-checkable form:
   **the `happy-gate` stage's model set is disjoint from the model sets of
   the stages that authored the plan it grades (`architect`, `revise`)**
   for the same request, as recorded in the evidence
   envelope's per-stage `model_invocations`. ("Same model, zero-shared-context
   principal" is a conceivable alternative but the envelope does not record
   per-invocation principals, so it is not claimable in v1 — unverifiable
   independence is not independence.) Verdict `GO | HOLD {named defects}`;
   `HOLD` routes back to critique/revise automatically. Its verdict is
   **evidence**, not authority.
2. **Approval (policy):** the policy engine consumes the evidence envelope and
   decides: auto-proceed, sampled review, or required human approval.

## Tier definitions

| Tier | Change classes | Reversibility assumption | Plan approval | Merge approval (initial) |
|---|---|---|---|---|
| **T0** | Docs, comments, formatting, non-executed config | Reversible | Auto | Auto-merge eligible once tripwires + revert automation exist **and the ADR-0004 bypass trust shift is accepted** (GitHub cannot enforce per-tier review; bypass moves enforcement to the policy engine, tripwired); human until then |
| **T1** | Tests, dev tooling, CI config (non-secret), dependency patch bumps | Reversible | Auto | Green checks + human approval; ratchets to sampled review |
| **T2** | Production source code | Reversible via revert | Auto | Human approval required |
| **T3** | Auth/identity, secrets handling, release/infra config, workflow definitions, `.agent/` skills, `contracts/` schemas + their invariant tests, ADRs and the reference architecture, CI workflow definitions, this policy | Compensatable or irreversible | **Human approval of the plan** | Human approval + security-review stage evidence |

**The normative T3 path list is `.lockedfiles`** (repo root); the mirror
block below and the table row above are derived views of it. The prose in
the T3 table row is a human-readable *summary* and carries no authority of
its own — any dispute between prose and globs resolves in favor of
`.lockedfiles`. The mirror block repeats the globs verbatim so that the
agreement is **machine-checked, not declared**: the committed test suite
(`contracts/tests/policy-consistency.test.mjs`, run by `npm test` alongside
the schema invariants) fails if this block and `.lockedfiles` diverge in
either direction.

<!-- lockedfiles-mirror:begin — keep in exact sync with .lockedfiles; the test suite enforces this -->
```text
contracts/schemas/*
contracts/tests/*
docs/policies/*
docs/architecture/adr/*
docs/architecture/reference-architecture.md
docs/critiques/*
docs/tickets/phase-1/*
.agent/workflows/*
.github/workflows/*
infra/plane-b/*
infra/plane-b/sudoers.d/*
.lockedfiles
.gitignore
AGENTS.md
```
<!-- lockedfiles-mirror:end -->

Tier is proposed at intake (deterministic classifier over **declared** target
paths + request type — declared in `targets[].paths` of the request envelope
per the 2026-11-17 schema amendment; a target that declares no paths fails
closed to T3) and recorded in the request envelope. Declared paths are a
requester assertion that sets the tier **floor**; any stage may **raise** a
tier mid-flight based on *actual* changed paths (e.g., codegen touched an
out-of-scope or undeclared path); tiers are never lowered mid-flight.

## The ratchet

Autonomy loosens only on measured evidence, per (workflow type × tier):

- **Chain-verification precondition:** a ratchet evaluation runs only after
  `verify-chain` (ADR-0007) has passed against the current evidence chain
  head. Autonomy never loosens on evidence whose integrity has not been
  verified since the last promotion; a failed verification freezes the
  ratchet at its current tier until resolved.
- **Independence precondition:** a ratchet evaluation runs only after the
  **evaluator-independence check** (named in ADR-0007's verification-tooling
  list) passes over every outcome in the trailing window: per request, the
  `happy-gate` stage's `model_invocations` model set is **non-empty and**
  disjoint from the
  `architect` and `revise` stages'. Non-empty is load-bearing: the empty set
  is disjoint from everything, and a gate that recorded zero invocations is
  exactly what a broken or faked evaluator looks like. The evidence schema
  also forbids it (probabilistic ⇒ `model_invocations` with `minItems: 1`,
  representable at zero only through a typed `pre_invocation_failure` with a
  failing verdict — and a gate refused before its first call still has an
  empty model set and still fails this check), but this check does not lean
  on the schema staying that way — defense in depth, both named. The entire ratchet rests on the evaluator signal
  being independent, and one routing-table edit could silently converge
  evaluator and generator — so, exactly like chain verification, autonomy
  never loosens on outcomes whose independence is asserted rather than
  checked. A failing check freezes the ratchet and excludes the affected
  outcomes from every future window.
- **Promotion rule (v0):** over the trailing **30 outcomes** for the (workflow
  type × tier): acceptance rate **≥ 95%** AND **zero policy violations** AND
  **zero reverts** → mandatory review downgrades to sampled review (T1), or
  sampled review downgrades to auto + tripwires (T0). (A prior draft also
  required "20 consecutive acceptances"; that criterion is dropped — at ≥95%
  over 30 it was nearly redundant, and dual thresholds invite gaming the
  weaker one.)
- **What counts as "accepted" — objective components required.** At n=1 the
  operator is both requester and reviewer, so a purely subjective acceptance
  signal is the operator grading their own homework. An outcome counts as
  accepted for ratchet purposes only with objective components recorded in the
  evidence envelope (`outcome.acceptance_basis`): **merged without manual
  modification**, **CI green at merge**, and **no revert within 14 days**.
  The human verdict is recorded alongside but cannot substitute for these.
- **n=1 honesty bound:** while the factory has a single operator, promotions
  beyond *sampled review* are **disabled for T2 and above**, regardless of
  track record. The ratchet's upper range (auto-proceed on production code) is
  designed-in but can only be exercised when acceptance signals include
  principals other than the requester (second maintainer, external users, or
  downstream consumers). This limitation is stated in collateral, not hidden.
- **Demotion rule:** any escaped defect, policy violation, or revert attributable
  to the workflow type immediately restores the stricter gate and resets the
  trailing window. Demotion is automatic; promotion is a human-confirmed
  policy change (T3, since it edits this policy).
- **Reversibility precondition:** no auto-merge at any tier until automated
  revert (and its test) exists for that repo class. Reversibility precedes
  autonomy.

## The sampling floor

Human review sampling never reaches zero: **minimum 10%** of auto-approved
outcomes per (workflow type × tier) are queued for human review after the fact.
Sampled verdicts (accept/reject + reasons) are labeled data feeding evaluator
calibration — the training-data supply chain that keeps independent evaluation
honest as synchronous review disappears (SF-CON-008).

## Kill switches (v0 bounds)

- Per-request: wall-time, token, USD, and tool-call ceilings from the request
  envelope; exceeded → checkpoint, halt, escalate with evidence.
- Loop detection: identical-action repetition and no-progress trajectories
  bound agent turns (enforced by stage adapter supervision).
- Global: a single factory-wide pause flag halts intake and suspends running
  workflows at their next checkpoint.
