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
3. **A designated final member performs live validation:** scripted live
   probes against the real realtime provider plus an operator-run checklist
   (camera, mic, screen-share, cost cutoff, failure surfaces), with results
   committed as evidence. The program is not done until this member merges.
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
