# Epic — Rehearsal v3

**Budget envelope: $150.00 USD**
**Product directory:** `products/video-call-evaluation-v3/`

## Mission

Build Rehearsal v3: a working, end-to-end AI interview-rehearsal web
application — a participant practices a realistic video-call interview with
an audio-only AI interviewer, receives contextual follow-ups grounded in
camera and shared-screen input, and finishes with an evidence-based
performance evaluation. Greenfield in `products/video-call-evaluation-v3/`
(Next.js, TypeScript, Tailwind, Vitest). The v1 and v2 directories are
read-only comparison baselines — never modified.

This is the factory's third attempt at this product and its validation run
for a fully autonomous end-to-end pipeline. v1 shipped but with poor UX;
v2 was wound down after its first member delivered a static mockup that
passed review. v3's defining requirement is therefore:

## Working software, not artifacts about software (non-negotiable)

1. **Every member's deliverable must run.** A member is not acceptable if
   its deliverable is a mockup, a static render, placeholder handlers, or
   documentation describing unbuilt behavior. Acceptance tests for every
   ticket must execute the actual product code (build + unit/integration
   tests at minimum) and fail if the behavior is simulated.
2. **Deterministic verification is armed from member 01.** Member 01's
   deliverable INCLUDES the product's test/build harness (`package.json`
   with `build`, `test`, `lint` scripts that pass) AND the factory-side
   registration so `test-commands` runs them for `products/video-call-evaluation-v3/`
   on every subsequent member. No member after 01 may merge on
   probabilistic review alone. (v2 lesson: the v2 product's 91 tests never
   ran deterministically because registration happened after the fact.)
3. **A designated final member delivers live validation — commit-only.**
   The member's deliverable is the validation *tooling*: scripted live
   probes against the real realtime provider (credentials supplied by the
   operator via environment at run time, never required for merge), an
   operator runbook, and a checklist covering camera, mic, screen-share,
   cost cutoff, and failure surfaces. Its acceptance criteria must be
   satisfiable entirely by committed files and commands runnable in the
   execution plane (probe tooling verified via dry-run/mock mode); no
   acceptance criterion may depend on operator-held credentials, physical
   hardware, or out-of-band participation. The operator then executes the
   runbook and commits the results to `docs/reports/rehearsal-v3/`; the
   program's completion claim rests on that committed evidence.
4. **Shared-artifact ownership:** the product README and any cross-member
   artifact have a named owning member per phase; the final member's
   checklist includes verifying the README truthfully describes the shipped
   product. (v2 lesson: a stale README read as a failed run.)

## Functional contract (carried from v2 PRD, abbreviated)

- Audio-only AI interviewer over a realtime provider; participant camera +
  optional screen share feed contextual follow-up questions.
- Bounded sessions: visible time, spend, and limit state; fail-closed cost
  cutoff; transparent permission and failure handling (no silent AI, no
  browser-default error dead-ends).
- Evidence-based evaluation report: structured, grounded in observable
  session evidence, explicit fairness constraints, no opaque scoring.
- Privacy posture surfaced in-product: what is captured, where it goes,
  what is retained.

The v2 PRD (`docs/epics/MAMBO-E-02-prior-art-v2-prd.md`) remains the
richest statement of personas, risks, and UX requirements; the v3 PM stage
should treat it as prior art — inherit what was ratified, improve where
v2's Gate D rulings pointed, and re-state (not reference) anything
load-bearing.

## Architect guidance (binding; from program 01a2716e escalations)

Prior decompositions of this epic escalated at the critique gate across
six program chains (01a2716e, 01a271a1, 01a27206, 01a27259, 01a2727f,
01a27288). These rulings are binding on the next decomposition:

1. **Formal models must exercise failure paths.** A model whose constants
   or state domains make violating states unreachable (e.g. a request
   generator that never produces an oversized request, a config fixed to
   valid values, a tautological conjunct) verifies nothing. The state
   space must include the violating inputs; the invariant must hold
   because the modeled behavior *rejects* them. `formal: required` is
   never downgraded.
2. **Spend lifecycle must make evaluation reachable.** Define the
   settlement of the realtime reservation explicitly: session end releases
   or settles the reservation *before* evaluation runs, from a trusted
   usage source; the nominal interview flow must terminate with an
   evaluation report. Model the stuck-reservation failure path formally.
3. **Capability chains must survive their own contract.** If evaluation
   retry requires a continuation capability, session end must return that
   successor (or a recovery endpoint must reissue the chain head). Define
   client recovery for a consumed-nonce/lost-response window — the server
   must offer a path to rediscover the current chain head. Model the
   lost-response path formally.
4. **Live validation is commit-only** per non-negotiable 3 above: tooling
   and runbook merge; the operator executes and commits results.
5. **Every consumable action's successor must be reachable on the nominal
   path.** If a capability-gated action (e.g. evaluation retry) requires a
   preceding state (e.g. `ended`) and chain head (e.g. `successor`), the
   nominal flow must contain the transitions that produce both — a
   terminal state only reachable through failure actions does not count.
   State this reachability as a checked property, not an assumption.
6. **Acknowledgement recovery must not depend on consumed credentials.**
   Replaying an accepted operation to recover a lost acknowledgement must
   be authenticated by the session's *current* valid capability chain head
   (the same recovery mechanism as the lost-response window), never by
   the consumed producer capability. Consumed-capability rejection and
   acknowledgement recovery are disjoint operations; a contract where the
   only replay credential is one the acceptance itself consumed is
   self-contradictory.
7. **The nominal lifecycle must be checked as reachability, not labeled.**
   The session model's accepted `end` action must actually transition the
   session out of its active phase into an ended/settling state; settlement
   must be enabled only by that transition; evaluation authorization and
   completion must follow settlement. The property that a completed
   evaluation report is reachable through exactly this path must be
   machine-checked as a temporal property in the spec's `cfg` (with the
   fairness assumptions it needs) — never a state invariant that holds
   vacuously and never a transition that merely labels an action `"end"`
   while leaving the phase unchanged (chain-4 rework defect, evidence
   seq 675). The checker's coverage gate independently requires every
   action on this path to fire.
8. **Provider-configuration verification is an operator action.**
   Execution-plane acceptance rests only on what a member can commit and
   a reviewer can deterministically check. Verifying the actual deployed
   provider project's settings (e.g. retention controls) belongs in the
   post-merge operator procedure. The implementation member commits the
   configuration check itself, a fail-closed runtime gate that refuses
   live behavior until the check passes against the deployed project,
   documentation of the required settings and operator procedure, and
   deterministic tests for check and gate — no live credentials in any
   committed acceptance path (chain-5 PRD defect, evidence seq 677/678).
9. **No live capture before provider verification.** Every journey and
   acceptance criterion must order the provider-contract and
   configuration gates strictly before any browser media acquisition:
   `getUserMedia`/`getDisplayMedia` (and any permission prompt that can
   create live tracks) may run only after supported-and-fresh provider
   verification passes. Unsupported or unverifiable providers are
   rejected before any capture exists (chain-6 PRD defect, evidence
   seq 679).

## Constraints for decomposition

- Members sized so each produces a runnable increment; no "scaffold-only"
  member without executable behavior and passing tests behind it.
- Ticket counts per member small (v2's 3-ticket member worked; prefer 2–4).
- Dependencies declared so the dispatch DAG can parallelize where honest.
- Each ticket's acceptance criteria name the exact commands that must pass.

## Budget

$150.00 USD envelope, declared here as the contract claim PRD lint will
check. Allocation across members is the decomposition's job; the envelope
is the operator's ceiling.

## Pipeline evidence requirements (program self-measurement)

Preserve evidence sufficient to compare v3 against v2/v1 honestly:
operator interventions count, cost per merged member, review rounds per
take, revision-take convergence (hill-climbing), defect escapes found at
live validation. Target: zero operator interventions between program
dispatch and the live-validation member's merge.
