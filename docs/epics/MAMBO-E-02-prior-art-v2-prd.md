# Rehearsal v2 — Product Requirements Document (PRIOR ART — program wound down)

> Preserved as prior art for the Rehearsal v3 epic
> (`MAMBO-E-02-rehearsal-v3.md`). Program MAMBO-7528 (v2) was wound down
> by the operator after its first member delivered a static mockup; this
> PRD remains the richest statement of personas, risks, and UX
> requirements. v3 planning should inherit what was ratified and re-state
> (not reference) anything load-bearing.

**Program:** MAMBO-20  
**Status:** Historical — ratified for v2, program wound down  
**Product directory:** `products/video-call-evaluation-v2/`  
**Budget envelope: $90.00 USD**

## Executive Summary

Rehearsal v2 is a greenfield, AI-powered interview rehearsal application that lets a participant practice a realistic video-call interview with an audio-only AI interviewer, receive contextual follow-up questions based on camera and shared-screen input, and finish with an evidence-based performance evaluation.

The product’s core value is confidence through actionable feedback: a participant can rehearse an interview in a bounded, transparent session and receive a structured report grounded in observable evidence rather than subjective inference.

Rehearsal v2 must meet the functional contract of the shipped v1-final product while delivering a materially better user experience. It is intentionally built as a self-contained Next.js, TypeScript, Tailwind, and Vitest application in `products/video-call-evaluation-v2/`. The existing v1 directory is a comparison baseline and must not be modified.

This program also measures the MAMBO program pipeline’s delivery quality. The product must preserve evidence about operator time, merged-member cost, review convergence, and live-validation defect escapes so the v2 delivery can be honestly compared with program-10.

## Problem Statement

Interview candidates need a safe, realistic way to practice speaking, presenting themselves on camera, and discussing work visible on a shared screen. Existing mock-interview approaches are either unavailable on demand, provide vague feedback, or create anxiety through opaque scoring and hidden data handling.

The urgent user problem is not merely “talk to an AI.” It is:

> Help me rehearse a high-stakes interview in a way that feels clear, private, bounded, and useful—and show me exactly what I can improve based on evidence from the session.

The current v1 product establishes the required technical and evaluation behavior but is rejected as the v2 design standard because its interaction and visual presentation can impose unnecessary cognitive load. Rehearsal v2 must preserve the hard-won runtime correctness while making permissions, session state, time, spend, limits, failures, and results immediately understandable.

The product must address these risks:

- A participant may not understand why they cannot begin a session.
- Browser permission denials and media-input loss can otherwise appear as broken or browser-default experiences.
- Realtime-provider failures can silently interrupt an interview or produce a silent AI participant.
- AI evaluation can feel arbitrary unless it is visibly evidence-based and constrained by explicit fairness rules.
- Live AI usage has financial consequences; session cost, caps, and cutoff behavior must be transparent and fail closed.
- Offline tests cannot prove live provider behavior, so the product must include scripted live probes and an operator-run validation checklist.

## User Personas

### 1. Interview Candidate — Primary User

**Goals**
- Practice an interview before a real interview.
- Receive specific feedback that identifies strengths and practical next steps.
- Know whether camera, microphone, screen share, time, and AI connection are working.
- Maintain confidence that the AI is evaluating observable performance rather than personal traits.

**Pain points**
- Unclear permission prompts and unexplained disabled controls.
- Overwhelming dashboards during a stressful conversation.
- Generic feedback that does not reference what happened.
- Uncertainty about whether an AI session is recording, charging money, or handling credentials safely.

**Behaviors**
- Uses a laptop or desktop browser with camera, microphone, and screen-share permissions.
- May rehearse close to an interview deadline.
- Needs to scan session status at conversational distance while focusing on the interview.
- May encounter denied permissions, disconnected media, provider interruption, evaluation failure, or a spend cutoff.

### 2. Operator / Live Validator — Product Acceptance User

**Goals**
- Run the application locally with a real `OPENAI_API_KEY`.
- Validate the actual OpenAI integration after offline verification.
- Confirm no long-lived credential reaches browser-visible state.
- Record honest evidence about program spend, failures, and human intervention.

**Pain points**
- Provider APIs drift from documented or model-trained assumptions.
- Live runtime defects historically escaped offline seams.
- Unratified assumptions about limits and budgets can interrupt a demo.
- Unstructured validation makes evidence and comparison unreliable.

**Behaviors**
- Runs the scripted OpenAI probe after deployment or key changes.
- Performs the named live-validation checklist after commits.
- Ratifies Gate P and Gate D, responds to material escalations, and has those minutes counted.
- Does not hand-author product code or artifacts within program-20.

### 3. Program Stakeholder — Evidence Consumer

**Goals**
- Assess whether v2 was delivered autonomously through the MAMBO program layer.
- Compare v2 with the v1 post-mortem without hiding defects or manual work.
- Understand program cost, review quality, and live-seam outcomes.

**Pain points**
- “Green” offline suites can obscure live failures.
- Aggregate success claims without source evidence are not credible.
- Human fixes may be silently folded into an autonomy claim.

**Behaviors**
- Reviews the final comparison deliverable and its evidence references.
- Uses the ledger and program records to inspect spend, reviews, escalations, and defects.

## User Journeys

### Journey 1: Prepare and Start a Rehearsal

1. The candidate arrives on Landing and sees one dominant call to action: prepare for a rehearsal session.
2. The candidate enters the role and job-description context required for the rehearsal.
3. The product requests camera, microphone, and screen-sharing permissions progressively rather than all at once.
4. The candidate sees an explicit status for each required input and an explanation when permission is denied or a stream is unavailable.
5. The candidate acknowledges consent for AI analysis.
6. The Start Session action becomes available only when all required setup conditions are met.
7. The candidate starts the session and transitions to Live Session.

**Friction points and design responses**

| Friction | Required response |
|---|---|
| Candidate does not know what is blocking Start Session | Show distinct camera, microphone, screen-share, consent, and intake states with a designed explanation and corrective action. |
| Browser permission is denied | Render an intentional denied-permission state with retry or browser-settings guidance; do not expose browser-default failure UI as the product experience. |
| Candidate worries about hidden limits | Surface session duration, relevant caps, and spend behavior before and during the session. |
| Candidate uses keyboard or reduced motion | All controls remain keyboard operable with visible focus; motion is purposeful and reduced when system preference requests it. |

### Journey 2: Conduct a Live AI Interview

1. The Live Session opens with an audio-only AI participant, the candidate’s camera preview, shared-screen preview, live transcript, connection state, time remaining, spend state, and unmistakable End Session control.
2. The browser establishes WebRTC against OpenAI using a server-minted ephemeral credential.
3. The AI greets the candidate by voice and continues a natural spoken interview.
4. The browser periodically samples camera and shared-screen frames and supplies bounded visual context to the AI.
5. The candidate speaks and receives spoken AI responses; the AI transcript is rendered using the GA Realtime event contract.
6. The candidate can glance at connection status, remaining time, and spend without reading dense explanatory text.
7. If any required media input ends, the session pauses and presents a clear reacquire-or-end path.
8. If the provider disconnects, the session pauses and presents an explicit reconnect-or-end path. Reconnect obtains a new ephemeral credential; it never reuses the prior credential.
9. If duration expires, the product ends the session. If spend becomes unavailable or reaches cutoff, the product enters a visible spend-cutoff pause and blocks further billable work.
10. The candidate ends the session intentionally using the primary end-session control.

**Friction points and design responses**

| Friction | Required response |
|---|---|
| AI audio is silent or unclear | Attach an explicit audio sink for the agent audio track; provide visible connection and transcript evidence. |
| Input loss interrupts a high-focus interaction | Stop capture safely, preserve retained evidence, name the lost input, and offer recovery without silent data loss. |
| Realtime connection fails | Do not silently end; present reconnect or end choices and retain continuity context server-side. |
| Spend or duration limits surprise the user | Make time remaining, spend state, session caps, and cutoff state continuously visible. |
| Dense transcript becomes hard to scan | Render readable, timestamped, live transcript content with clear speaker distinction. |

### Journey 3: Receive, Review, and Reuse Evaluation Results

1. End Session stops media capture, awaits flush of the bounded producer→capability-authenticated ingestion→server session-record evidence pipeline, and finalizes bounded transcript turns and sampled camera and shared-screen frames in memory.
2. The server selects at most 48 retained frames for evaluation and submits the permitted evaluation evidence to the pinned evaluation model.
3. While evaluation is in progress, the Results state shows a designed loading experience and communicates that evidence is being analyzed.
4. On success, the candidate sees overall score out of 100 prominently, then a scannable visualization of all ten categories.
5. The candidate reviews session summary, strengths, weaknesses, timestamped observations, actionable recommendations, and any insufficient-evidence flags.
6. The candidate copies or exports the report.
7. If evaluation fails, times out, or produces an invalid report, the candidate sees a named failure state, can retry manually if spend admission permits it, or can start a new session.
8. Start New Session clears retained session evidence and returns the candidate to Landing.

**Friction points and design responses**

| Friction | Required response |
|---|---|
| Score feels subjective | Make evidence-based observations and insufficient-evidence flags visible in the report. |
| Ten categories become a wall of text | Use a scannable visualization, with details subordinate to score hierarchy. |
| Evaluation call fails | Never render partial or unvalidated results; explicitly present Retry Evaluation and Start New Session. |
| Candidate wants to retain feedback without stored recordings | Provide report copy/export without adding recording, replay, or persistent-session scope. |

### Journey 4: Operator Validates Live Provider Seams

1. The operator installs, configures, builds, and serves the self-contained product according to its README.
2. The operator runs the scripted `probe:openai`-style probe using a real server-side `OPENAI_API_KEY`.
3. The probe performs a real GA client-secret mint, reports a redacted credential prefix and essential metadata, and exits non-zero on failure.
4. The operator executes the numbered live-validation checklist against a real local or deployed build.
5. The operator validates Start gating, credential containment, live voice interaction, reconnect credential rotation, visual-context behavior, evaluation behavior, and spend-cutoff behavior.
6. The operator records outcomes as run evidence rather than committing secrets, real transcripts, raw provider payloads, recordings, or billing logs.
7. Any factory infrastructure failure is recorded separately as factory maintenance; any product defect escape is counted in the v1-versus-v2 comparison.

## Feature Requirements

### P0: Self-contained v2 product foundation

Create Rehearsal v2 entirely within `products/video-call-evaluation-v2/` as a self-contained Next.js, TypeScript, Tailwind, and Vitest application. The product must include its own package manifest, lockfile, configuration, README, source, tests, and scripts. It must not modify v1, factory crates, locked paths, or files outside the v2 directory.

- [ ] A fresh checkout can install, test, lint, build, and serve the product by following only `products/video-call-evaluation-v2/README.md`.
- [ ] The implementation creates, modifies, and deletes files only under `products/video-call-evaluation-v2/`.
- [ ] The offline test suite performs no network calls.

### P0: Ratified design mockup and Rehearsal Dark experience

Produce a static HTML design mockup covering Landing, Live Session, and Results at desktop and mobile breakpoints before UI implementation. The mockup is a Gate D artifact and is the visual ground truth for UI members.

The product must use Rehearsal Dark as its foundation: colors are defined once as CSS custom properties in one global stylesheet; no raw UI hex values appear elsewhere. The design must use linear-grade minimalism, one accent color with one semantic job, typographic hierarchy over excessive boxes, generous whitespace, at most one signature flourish, and purposeful motion only.

- [ ] The design mockup includes desktop and mobile representations of all three screens plus loading, empty, error, denied-permission, paused, and evaluation-failure states.
- [ ] UI implementation materially matches the Gate-D-ratified mockup for screen hierarchy, primary actions, responsive behavior, and designed states.
- [ ] Every interactive control is keyboard operable, has a visible focus state, meets WCAG AA contrast on Rehearsal Dark, and respects reduced-motion preferences.
- [ ] Landing has one dominant call to action; Live Session has one unmistakable End Session control; Results presents overall score before supporting detail.
- [ ] Spend, caps, and session limits are surfaced in the UI rather than hidden.

### P0: Progressive rehearsal setup and start gating

Provide a Landing screen where a candidate supplies role and job-description context, progressively enables camera, microphone, and screen sharing, acknowledges consent for AI analysis, and starts a session only after all required conditions are satisfied.

- [ ] Start Session remains disabled and inert until role/job-description intake is valid, camera is active, microphone is active, screen sharing is active, and consent is acknowledged.
- [ ] Each missing, unavailable, or denied setup condition has an explicit designed state and corrective action.
- [ ] Revoking or disabling any required input before session start makes the session unstartable.
- [ ] No session starts without explicit consent acknowledgement.

### P0: Secure GA Realtime connection and bounded live conversation

Use the pinned OpenAI Realtime model `gpt-realtime-2.1` for the live session. `gpt-realtime-2.1-mini` is permitted only as a fallback after a primary-model provider 5xx response. Use `gpt-4o-mini-transcribe` for input transcription. No model changes are permitted without operator sign-off.

The server must retain the long-lived `OPENAI_API_KEY`. The browser may receive only an ephemeral `ek_…` credential minted through GA `POST /v1/realtime/client_secrets`, then establish WebRTC SDP through GA `POST /v1/realtime/calls`. Session-mutating internal routes must require the server-issued session capability.

- [ ] The long-lived `OPENAI_API_KEY` is absent from the repository, client bundle, browser-visible route responses, logs, and browser-executed modules.
- [ ] The browser authenticates to the Realtime provider only with a server-minted ephemeral credential.
- [ ] The initial mint uses `gpt-realtime-2.1`; fallback to `gpt-realtime-2.1-mini` occurs only after a provider 5xx from the primary mint.
- [ ] A healthy live session provides bidirectional voice conversation, including an AI voice greeting before the participant’s first utterance.
- [ ] The application attaches an explicit agent-audio sink so a connected agent cannot be silently inaudible.
- [ ] Reconnect mints and uses a fresh ephemeral credential, never persists or reuses the prior credential.
- [ ] Capability-authenticated routes reject missing, malformed, mismatched, or cross-session capabilities without mutating session state.

### P0: Live-session clarity, media recovery, and hard caps

Provide a Live Session screen that is glanceable at conversation distance. It must show connection state, time remaining, spend state, readable live transcript, candidate camera preview, shared-screen preview, per-input state, and End Session.

The session must enforce these v1-final caps: 60 completed responses including the greeting, 200 turns, 240 session frames, 48 evaluation frames, a 6,000 UTF-8-byte aggregate evaluation-transcript cap enforced before provider invocation on a Unicode code-point boundary, `max_output_tokens: 1000` asserted on the realtime session echo, a 4,000-token evaluation output cap, a 60-second evaluation timeout, the inherited evaluation request-size bound, and 15-minute session duration. Reservation calculations must use the inherited pinned pricing snapshot and rates.

- [ ] The Live Session visibly presents connection state, time remaining, spend state, transcript, camera state, screen-share state, and End Session without requiring dense reading.
- [ ] The session configuration nests audio under `session.audio.{input,output}` and never relies on top-level `session.voice`.
- [ ] The application asserts `max_output_tokens: 1000` against the provider session echo and tears down before generated output if the echo does not confirm that value.
- [ ] Client-generated item IDs are no longer than 32 characters.
- [ ] When camera, microphone, or screen-share input ends, the session pauses capture and presents reacquire-or-end controls; it resumes only when every required input is active.
- [ ] When the realtime provider disconnects, the session stops new activity and presents Reconnect or End Session; it does not reconnect automatically.
- [ ] The session ends automatically at 15 minutes and does not exceed the stated response, turn, frame, aggregate evaluation-transcript, evaluation-output-token, evaluation-timeout, request-size, or realtime output-token caps.

### P0: Evidence-based evaluation and validated Results

On End Session, stop media capture and evaluate bounded, retained in-memory evidence using pinned evaluation model `gpt-6.2-sol`. The browser must capability-authenticate ingestion of bounded transcript turns and timestamped sampled camera and shared-screen frames into the server session record during the session. End Session must await all accepted evidence flushes before finalization; the server must select no more than 48 retained frames and a transcript bounded to 6,000 UTF-8 bytes on a Unicode code-point boundary before provider invocation. The report must include overall score out of 100; ten category scores out of 10 or explicit insufficient-evidence flags; session summary; strengths; weaknesses; timestamped observations; and actionable recommendations.

The ten categories are Presence, Dress Code, Body Language, Communication, Conversation, Environment, Screen Content, Screen Activity, Professionalism, and Overall Performance.

The evaluation prompt must contain this sentence verbatim:

> “Evaluations must be evidence-based, avoid judgments about physical attractiveness, protected characteristics, personality or inferred emotions, and flag insufficient evidence.”

- [ ] The evaluation prompt contains the fairness-rules sentence verbatim.
- [ ] Bounded transcript turns and timestamped sampled frames from both camera and shared-screen producers are capability-authenticated into the server session record before finalization; the application awaits flush completion before evaluation begins.
- [ ] Evaluation selects at most 48 retained server-record frames and an aggregate transcript no larger than 6,000 UTF-8 bytes, truncated before provider invocation only on a Unicode code-point boundary.
- [ ] The report includes overall score out of 100 and all ten required categories as a score out of 10 or an explicit insufficient-evidence flag.
- [ ] The report includes session summary, strengths, weaknesses, at least three timestamped observations, and at least three actionable recommendations when evidence permits.
- [ ] A category without supporting evidence is flagged as insufficient evidence rather than scored.
- [ ] The Results screen renders the category breakdown as a scannable visualization rather than only a wall of text.
- [ ] The Results screen supports copying or exporting the validated report.
- [ ] Partial, malformed, or unvalidated evaluation output is never rendered as a report.
- [ ] Evaluation failure, timeout, or validation failure presents a designed failed-evaluation state with failure category, Retry Evaluation, and Start New Session.
- [ ] Retry Evaluation is manual only, uses retained evidence, is separately accounted, and is blocked after spend cutoff.
- [ ] Start New Session returns to Landing and clears retained in-memory evidence in the same server process.

### P0: Reservation-backed spend safety and transparent limits

Use server-side reservation-backed accounting for all priced operations. Defaults are a $4.50 USD spend cutoff and a $5.00 USD reservation ceiling, with `SPEND_CUTOFF_USD` and `RESERVATION_CEILING_USD` as positive-number overrides. The product must fail closed when usage is missing, null, malformed, negative, non-finite, or otherwise unpriceable.

- [ ] A billable operation starts only when accounted cost is below the configured cutoff and accounted cost plus outstanding reservations plus candidate reservation is at or below the configured ceiling.
- [ ] Unknown or unpriceable usage is never treated as zero cost and forces a fail-closed cutoff state.
- [ ] On cutoff or unpriceable usage, the product stops capture, closes the provider connection, visibly identifies the spend-cutoff reason, retains viewable evidence, and prohibits reconnects, evaluations, and evaluation retries for that session.
- [ ] Reservations settle or release exactly once on confirmed usage or a known zero-cost pre-provider failure; uncertain exposure remains reserved.
- [ ] The UI exposes current spend state, session duration limit, and relevant caps during the session.
- [ ] Provider-owned payload parsing tolerates unknown additive fields while rejecting missing or malformed fields needed for price calculation.

### P0: Verified provider-wire facts and parser resilience

Implementation and relevant member tickets must treat the following as non-rediscoverable ground truth:

1. GA realtime event names: `response.output_audio_transcript.{delta,done}` (NOT the beta `response.audio_transcript.*`); `conversation.item.input_audio_transcription.completed`.
2. Session config nests audio under `session.audio.{input,output}`; top-level `session.voice` is rejected on the GA surface.
3. Client item ids are capped at 32 characters.
4. Mint payload shape follows the GA `client_secrets` request and response forms landed in v1 under MAMBO-10-04.
5. Next.js route modules may not share a module graph; cross-route in-process state must live on an explicit `globalThis` singleton. This singleton is suitable only for the explicitly scoped single-process local product and is not durable across process restart, horizontal replicas, or serverless isolate changes.
6. An agent-audio sink must be explicitly attached; strict-Zod parse boundaries guard structural-typing leaks; flushes are awaited.
7. Provider-owned payload schemas are tolerated additively: unknown provider fields never fail parsing. Application-owned boundaries remain strictly validated.

- [ ] Offline tests cover the GA event names, nested audio session shape, client-item-ID limit, mint payload parsing, singleton store behavior, attached agent-audio handling, strict application-owned parse boundaries, awaited flush behavior, and additive provider parsing.
- [ ] Cross-route session state is held through an explicit `globalThis` singleton rather than assuming shared Next.js route-module state.
- [ ] Every provider seam is isolated in offline tests and has a scripted live probe or named operator live-validation step.

### P0: Operational documentation, live validation, and comparison evidence

Provide a product README, a `probe:openai`-style scripted live probe, and an operator live-validation checklist with named steps. The probe must make a real GA mint only when invoked explicitly and must never be invoked by offline test commands.

The final product documentation must include a committed comparison-evidence template that names the authoritative program ledger and run-record sources, identifies the v1 post-mortem and its approximately twelve human fix commits as the baseline, and gives calculation instructions for operator-minutes, program spend, cost per merged member, review rounds, non-convergence, live-validation defect escapes, human fixes, and separately reported factory-maintenance events. The template must use only source references and calculation instructions available at commit time; it must not assert final values that arise after its producing member commits or from later operator validation.

- [ ] The README documents setup, environment variables, local run/test/lint/build commands, architecture, model pins, caps, spend behavior, no-persistence behavior, and the single-process-only durability limits of the `globalThis` session store.
- [ ] The scripted live probe performs one explicit real GA mint, redacts credential output, exits non-zero on failure, and is not invoked by offline test commands.
- [ ] The README explicitly maps the mint probe to GA credential-mint validation only and maps each remaining provider seam to a numbered manual checklist step.
- [ ] The operator checklist has numbered, named steps for Start gating, credential containment, live voice interaction, fresh reconnect credentials, visual-context behavior, evaluation behavior, and spend-cutoff behavior.
- [ ] The checklist prohibits committing API keys, `.env` files, recordings, real transcripts, raw provider payloads, and live billing logs.
- [ ] Final comparison documentation commits evidence-source references and reproducible calculation instructions for operator-minutes, total program spend, dollars per merged member, review rounds, non-convergence events, live-validation defect escapes, and any human fixes; final values are obtained from the referenced ledger and run evidence after the applicable program and operator activities complete.
- [ ] Factory-maintenance events are reported separately from product defects.

### P1: Responsive mobile support

The product must provide coherent mobile breakpoints for all three screens, including permissions, live-session status, transcript readability, Results visualization, copy/export controls, and failure states.

- [ ] The ratified mockup and implemented product provide mobile layouts for Landing, Live Session, and Results without hiding required state, primary actions, spend, caps, or accessibility affordances.

### P1: Purposeful motion and feedback

Use motion only to communicate state change, such as permission completion, session connection, pause, recovery, result loading, or report readiness. Decorative animation is out of scope.

- [ ] When reduced motion is requested, nonessential transitions and animated state treatments are removed or reduced without removing status clarity.

### P2: Future enhancements explicitly out of scope

The following are not part of v2 unless separately proposed and ratified: user accounts, persistent storage, database-backed session history, recording export, replay, multi-party sessions, AI avatar or synthetic face, deployment infrastructure, external fact-check grounding, internationalization, fine-tuning, provider abstraction, or models other than the pinned OpenAI models.

No acceptance criterion is required because this is an explicit scope boundary rather than a behavioral feature.

Named invariants:
- INV-1: The v2 product is self-contained under `products/video-call-evaluation-v2/` and does not modify v1 or factory code. (from: P0: Self-contained v2 product foundation)
- INV-2: UI implementation conforms to the Gate-D-ratified static mockup for all three screens and responsive states. (from: P0: Ratified design mockup and Rehearsal Dark experience)
- INV-3: A session cannot start until valid intake, camera, microphone, screen share, and consent are all present. (from: P0: Progressive rehearsal setup and start gating)
- INV-4: The browser never receives or exposes the long-lived OpenAI API key. (from: P0: Secure GA Realtime connection and bounded live conversation)
- INV-5: A reconnect uses a newly minted ephemeral credential and never reuses a prior credential. (from: P0: Secure GA Realtime connection and bounded live conversation)
- INV-6: A live session pauses safely when a required input or provider connection is lost and does not silently resume. (from: P0: Live-session clarity, media recovery, and hard caps)
- INV-7: Realtime output is not accepted unless the echoed session configuration confirms `max_output_tokens: 1000`. (from: P0: Live-session clarity, media recovery, and hard caps)
- INV-8: Evaluation output is rendered only after it passes report validation. (from: P0: Evidence-based evaluation and validated Results)
- INV-9: Categories without supporting evidence are explicitly flagged rather than scored. (from: P0: Evidence-based evaluation and validated Results)
- INV-10: A billable operation is never started when accounted cost plus reservations would exceed the configured reservation ceiling. (from: P0: Reservation-backed spend safety and transparent limits)
- INV-11: Missing or unpriceable usage permanently fails closed for further billable work in that session. (from: P0: Reservation-backed spend safety and transparent limits)
- INV-12: Provider payloads accept unknown additive fields while application-owned boundaries remain strictly validated. (from: P0: Verified provider-wire facts and parser resilience)
- INV-13: Offline tests never contact the network, and live provider validation occurs only through explicit operator-run probes and checklist steps. (from: P0: Operational documentation, live validation, and comparison evidence)

```verdict
REPORT
```