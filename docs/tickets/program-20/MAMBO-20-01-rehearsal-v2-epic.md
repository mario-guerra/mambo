# MAMBO-20-01 — Epic: Rehearsal v2 (AI video-call evaluation, rebuilt through the program pipeline)

**Program:** 20 · **Entry:** epic → full program layer (pm → PRD →
Gate P → architecture → design-verify → ticket DAG → Gate D →
dispatch) · **Status:** PROPOSED — blocked on MAMBO-8-03 (OpenAI-direct
config + green live probe) and operator ratification of the model
mapping and budget split.

**Spec basis:** operator directives and answers of 2026-12-10 (epic
entry; $100 funds build + runtime validation; model mapping proposed by
foreman, ratified by operator; new sibling directory; v1-final product
contract; this epic drafted for review). The v1 product contract of
record is `docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md`
**as amended** by its §2 operator rulings and the MAMBO-10-03/10-04
corrections, with `products/video-call-evaluation/README.md` as the
narrative of the shipped v1 ("v1-final"). Both travel with this epic as
pinned context.

## 1. Mission

Rebuild the Rehearsal product — an AI-powered video-call interview
evaluation app — as **v2**, greenfield, in
`products/video-call-evaluation-v2/`, by submitting this epic through
the program layer and letting the factory plan, decompose, build, and
verify it end-to-end. v1 (`products/video-call-evaluation/`) is the
comparison baseline and MUST NOT be modified.

This program is simultaneously a product delivery and the factory's
first full-depth external validation since program-10: program-10
predates the program layer (hand-sequenced tickets, monolithic spec,
review non-convergence, ~12 human fix commits at live seams, one member
landed manually after five failed takes). Program-20 exists to measure
whether the machinery built since — ADR-0012 program layer, design
verification, honest-stop review discipline, live-seams policy — closes
those gaps.

## 2. Product contract (v1-final, binding)

The PRD and member tickets MUST satisfy the v1-final contract. Summary
of its load-bearing clauses (the pinned documents control on any
conflict):

1. **Three screens**: Landing (role/job-description intake, mic+camera
   gating), Live Session (WebRTC realtime voice + periodic vision
   frames, live transcript, countdown, end-session), Results
   (evaluation report). Next.js + TypeScript + Tailwind + Vitest.
2. **Models (product runtime, pinned)**: `gpt-realtime-2.1` (fallback
   `gpt-realtime-2.1-mini` on 5xx only), `gpt-4o-mini-transcribe`,
   evaluation `gpt-6.2-sol`. Changing any requires operator sign-off.
3. **Evaluation report**: 10 categories scored /10 plus overall /100;
   the fairness-rules sentence appears VERBATIM in the evaluation
   prompt.
4. **Credential handling**: server-held API key only; browser receives
   an ephemeral `ek_…` secret minted via GA
   `POST /v1/realtime/client_secrets`; WebRTC SDP via
   `POST /v1/realtime/calls`; capability-authenticated internal routes.
5. **Spend machinery**: reservation-backed, fail-closed on unpriceable
   usage; cutoff/ceiling defaults $4.50/$5.00, env-overridable.
6. **Caps** (as v1-final): 200 turns, 240 session frames, 48 eval
   frames, 6000-byte transcript chunks, `max_output_tokens: 1000`
   asserted on session echo, 15-minute session duration.
7. **Design language**: the Rehearsal Dark palette (tokens defined
   once, e.g. bg `#0a1018`) remains the foundation, but v1's visual
   execution is NOT part of the contract — see §3, which supersedes
   v1's layouts wholesale.
8. **Operational deliverables**: product README, `probe:openai`-style
   scripted live probe, and an operator live-validation checklist with
   named steps.

## 3. UI quality bar (new for v2 — supersedes v1's visual execution)

Operator verdict (2026-12-10): v1's UI is rejected as the quality bar.
v2 must be a first-class product experience users genuinely enjoy; if
it induces cognitive load or friction, it has failed regardless of
functional correctness. Binding on the PRD, the architecture, and
every UI member:

1. **Design before build**: the planning phase produces a static HTML
   mockup of all three screens (desktop + mobile breakpoints) as a
   first-class artifact. The mockup travels with the ticket DAG into
   Gate D — the operator's DAG ratification covers it — and is pinned
   as ground truth for every UI member. UI members that diverge from
   the ratified mockup are not done.
2. **Principles** (the factory's established dashboard standard,
   applied to Rehearsal): linear-grade minimalism; one accent color
   doing one job; typographic hierarchy over boxes and borders;
   generous whitespace; at most one signature flourish; purposeful
   motion only (no decorative animation); every loading, error, empty,
   and denied-permission state explicitly designed, never
   browser-default.
3. **Screen intent**: Landing — one dominant call to action,
   permissions requested progressively with designed denial states.
   Live Session — glanceable at conversation distance: connection
   state, time remaining, and spend visible without reading; readable
   live transcript; one unmistakable end-session control. Results —
   overall score prominent, 10-category breakdown scannable as a
   visualization (not a wall of text), report exportable/copyable.
4. **Accessibility**: keyboard operable end-to-end, visible focus
   states, WCAG AA contrast on Rehearsal Dark, reduced-motion
   respected.
5. **Honesty in UI**: spend, caps, and session limits are surfaced to
   the user, not hidden — the product inherits the factory's
   evidence-over-vibes posture.

## 4. Pinned verified facts (verbatim into the PRD and relevant tickets)

Program-10's live defects ALL escaped at offline-stubbed seams. These
facts were verified against the live GA surface and are
non-rediscoverable budget: members treat them as ground truth.

1. GA realtime event names: `response.output_audio_transcript.{delta,done}`
   (NOT the beta `response.audio_transcript.*`);
   `conversation.item.input_audio_transcription.completed`.
2. Session config nests audio under `session.audio.{input,output}`;
   top-level `session.voice` is rejected on the GA surface.
3. Client item ids are capped at 32 characters.
4. Mint payload shape per MAMBO-10-04: GA `client_secrets` request/
   response forms as landed in v1.
5. Next.js route modules may not share a module graph: cross-route
   in-process state MUST live on an explicit `globalThis` singleton.
6. An agent-audio sink must be explicitly attached (silent-agent
   defect class); strict-Zod parse boundaries guard structural-typing
   leaks; flushes are awaited.
7. Provider payloads are tolerated additively: unknown fields never
   fail parsing.

## 5. Process requirements (program-10 lessons, binding on planning)

1. **Decomposition**: no monolithic member tickets; the ticket DAG
   stage sizes members so each is independently reviewable (the L-size
   10-01 monolith produced review non-convergence).
2. **Live seams**: every member touching a provider seam carries a
   `## Live seams` section; every stubbed seam ships a scripted live
   probe; offline suites never touch the network.
3. **Derived requirements escalate**: anything material not in this
   epic or the PRD (a cap, a ceiling, a behavioral rule) is proposed
   to the operator for ratification, never silently inferred
   (program-10's unratified spend ceiling paused a live demo).
4. **Acceptance-authority split**: offline-verifiable criteria gate
   the pipeline; live halves land on the operator's post-commit
   checklist with named steps.
5. **Self-containment**: everything under
   `products/video-call-evaluation-v2/`; no factory-crate changes; no
   edits to v1 or any locked path.

## 6. Budget (operator ratifies)

The $100 OpenAI demo-key grant (operator-stated: operator directive,
2026-12-10) is partitioned $90 program envelope (submitted as
`--budget-usd 90`; operator-stated: "We can go as high as 90 for the
program envelope", 2026-12-10) / $10 operator live-validation headroom
(derived: remainder of the grant; real v2 sessions cost well under $1
each in v1). **Ratified:** operator, 2026-12-10 — $90 envelope / $10
live-validation headroom. Envelope exhaustion is an honest stop that
escalates to the operator, who decides whether validation headroom is
reassigned to the build.

## 7. Comparison deliverable (v1 vs v2 — the point of the exercise)

The program's evidence must afford an honest comparison against the
v1 post-mortem. The final member (or the v2 README) records, with
evidence references:

- **operator-minutes** consumed (gate ratifications + escalations +
  live validation), vs v1's hands-on build;
- **$ per merged member** and total program spend, from the ledger;
- **review rounds per member** and any non-convergence events;
- **defect escapes discovered at live validation**, vs v1's ~12
  human fix commits at live seams.

No grade inflation: if v2 needs human fixes, they are counted, not
hidden.

**Eval-scope rule (operator-stated, 2026-12-10):** the v2 product is
built ENTIRELY by the MAMBO pipeline. The foreman dispatches no lanes,
authors no code, and edits no artifacts inside program-20; the only
human actions are the operator's Gate P and Gate D ratifications and
any escalation responses, all of which are counted as
operator-minutes. Factory pre-flight (MAMBO-8-03) is test-rig setup
and is outside the measured scope. If the factory itself breaks
mid-program (an infrastructure failure, not a product defect), the
repair is recorded as factory maintenance, reported separately and
explicitly in the comparison — never silently folded into the product
result.

## 8. Submission (after MAMBO-8-03 AC5 is green and the model mapping (8-03 §2.1) and budget split (§6) are ratified)

The OPERATOR submits (eval-scope rule: work enters the pipeline by
operator hand), with `MAMBO_OPERATOR_PRINCIPAL`/`MAMBO_OPERATOR_TOKEN`
set and this file committed at `HEAD`:

```
mambo program docs/tickets/program-20/MAMBO-20-01-rehearsal-v2-epic.md \
  --budget-usd 90 \
  --path docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md \
  --path products/video-call-evaluation/README.md
```

Gate P: operator ratifies the PRD. Gate D: operator ratifies the
ticket DAG; that single approval grants dispatch authority for all
members, after which the program runs autonomously to the stated
budget and escalation bounds.
