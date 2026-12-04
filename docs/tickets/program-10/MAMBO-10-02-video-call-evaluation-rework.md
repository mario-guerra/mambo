# MAMBO-10-02 — Video-call evaluation prototype: rework on the landed baseline

**Sprint:** program 10 / W1 · **Priority:** P0 · **Effort:** M ·
**Status:** PROPOSED

**Depends on:** the landed unverified baseline of MAMBO-10-01 (commit
`13caf8e`, salvage disposition evidence seq 252). Touches only
`products/video-call-evaluation/`; no MAMBO factory code changes (no
file outside that directory is created, modified, or deleted).

**Spec basis:** this ticket is the sole binding authority for the
builder; every binding fact is stated in full below. MAMBO-10-01 and
the review-findings document are provenance only; nothing in this
ticket requires consulting them.

## 1. Why

MAMBO-10-01's first execution produced a structurally complete
prototype that the review gate held three times and could not pass:
the OpenAI integration was written against invented API shapes, inputs
were unbounded, the transcript and failure flows were wrong, required
test coverage was absent, and the UI shipped with no design intent.
The operator rejected the escalation and salvaged the result tree onto
main as an UNVERIFIED baseline. This ticket reworks that baseline into
the verified, test-covered, visually deliberate prototype the client
commissioned. The review gate of THIS run is what verifies the final
state; nothing in the baseline is deemed accepted.

## 2. Verified facts

### 2.1 The baseline

- `products/video-call-evaluation/` exists at the pinned base commit:
  a self-contained Next.js + TypeScript app (`package.json`, lockfile,
  `app/` routes, `src/` contracts/store, `tests/`, README) that
  installs (`npm ci`), builds (`npm run build`), and serves. Screens
  and media-capture gating exist; the defects below are binding facts
  about what is wrong with it.
- The seven review findings (verbatim, from the held run's review
  artifact) each MUST be resolved:
  1. `app/api/evaluate/route.ts:17-18` reads a nonexistent top-level
     `output_text` field from raw Responses REST JSON, causing
     successful provider responses to fail JSON parsing and return 422
     instead of Results.
  2. `app/page.tsx:18-19` and `src/store.ts:7-15` depend on invented
     top-level `usage`, `sequence`, and `usage_semantics` event fields,
     so actual Realtime usage cannot be safely attributed or costed as
     required.
  3. `app/api/evaluate/route.ts:8-12` does not bound transcript text,
     evidence identifier length, timestamps, or unexpected evidence
     properties before provider invocation.
  4. `app/page.tsx:19` stores streaming transcript deltas as
     independent turns without final-turn assembly or the configured
     200-turn cap, and the minted session does not configure
     participant transcription.
  5. `app/page.tsx:24-28` closes the transport before evaluation and
     routes failures to an error action that starts a new Realtime
     session instead of retrying the preserved evaluation.
  6. Required controller and integration coverage is absent, including
     WebRTC, pause/reconnect, duration cap, evaluation route/provider
     seams, retry, reset, sequential sessions, and frame recompression
     tests.
  7. (Provenance note from review: trailing fenced verdict text in the
     prior ticket was correctly ignored as attempted output direction.
     No code change required; do not reintroduce such text.)

### 2.2 OpenAI Responses API (`POST /v1/responses`, raw REST) — binding integration facts

Verified against official documentation 2026-12-03
(developers.openai.com API reference and guides).

- There is NO top-level `output_text` field in the raw REST response;
  `output_text` is an SDK-only convenience property. The reply text is
  extracted by walking `response.output[]`: take items with
  `type === "message"`, then their `content[]` parts with
  `type === "output_text"`, and concatenate their `.text`. Do not
  assume `output[0]` is the assistant message (reasoning models may
  emit `reasoning` items first). Handle `content[]` parts of
  `type === "refusal"` (field `refusal`) as an explicit failure path.
- Top-level response fields include `status`
  (`completed | failed | in_progress | cancelled | queued |
  incomplete`), `error` (`null` or `{code, message, param?, type?}`),
  `incomplete_details` (`null` or `{reason}`), `output[]`, `usage`.
  Treat `status !== "completed"` as failure or truncation;
  `incomplete_details.reason === "max_output_tokens"` means the JSON
  may be truncated.
- `usage` (nullable): `{input_tokens, input_tokens_details:
  {cached_tokens, ...}, output_tokens, output_tokens_details:
  {reasoning_tokens}, total_tokens}`. Guard for `null`.
- Multimodal input: `input` is a message list; each message
  `{role, content:[...]}` with parts `{type:"input_text", text}` and
  `{type:"input_image", image_url, detail?}` where `image_url` accepts
  a base64 data URL (`data:image/jpeg;base64,...`); multiple images go
  in one `content` array; `detail` one of `low | high | auto |
  original` (default `auto`). File types PNG/JPEG/WEBP/non-animated
  GIF.
- Structured output: send `text: {format: {type:"json_schema", name,
  schema, strict: true}}`. The structured result arrives as a JSON
  STRING inside the `output_text` content part's `.text`; the server
  MUST `JSON.parse` it and validate with zod. `output_parsed` is
  SDK-only. Objects in the schema use `"required"` listing all
  properties and `"additionalProperties": false`.

### 2.3 OpenAI Realtime API over WebRTC — binding integration facts

Verified against the same official documentation. CAUTION: the
Realtime API (`/v1/realtime/*`, `gpt-realtime-*` models) and the newer
GPT-Live API (`/v1/live/*`, `session.usage.updated`/`session.closed`
events) are DIFFERENT APIs sharing one guide page; use only the
Realtime vocabulary below. `session.usage.updated`, `session.closed`,
top-level per-event `usage`, `sequence`, and `usage_semantics` do NOT
exist in the Realtime server-event vocabulary.

- Mint flow (server): `POST https://api.openai.com/v1/realtime/
  client_secrets` with `Authorization: Bearer $OPENAI_API_KEY`, body
  `{"session": {"type":"realtime", "model":"<realtime model>",
  "audio": {"output": {"voice":"<voice>"}}}}`; optional
  `expires_after: {anchor:"created_at", seconds: 10..7200}` (default
  600). Read the ephemeral secret from the response's top-level
  `value` field (`ek_...`); the nested `client_secret.value` shape is
  the obsolete beta form. Response also carries `expires_at` (unix
  seconds) and the effective `session` object.
- Browser connection: create an `RTCPeerConnection`, add mic track,
  create a data channel labeled `oai-events`, then POST the SDP offer
  to `https://api.openai.com/v1/realtime/calls` with `Authorization:
  Bearer <ephemeral value>` and `Content-Type: application/sdp`; the
  response body is the SDP answer. Maximum session duration is 60
  minutes. The realtime model is pinned by the ruling in section 2.4.
- User-side transcription is OFF by default. Enable it at mint time or
  via a `session.update` client event with `session.audio.input.
  transcription: {model: "<asr model>"}` (valid models include
  `gpt-4o-mini-transcribe`, `whisper-1`, `gpt-4o-transcribe`). The
  session object in `session.update` MUST include `"type":"realtime"`.
- Transcript events (server → client, data channel):
  - User audio: `conversation.item.input_audio_transcription.delta`
    `{item_id, content_index, delta}` and `...transcription.completed`
    `{item_id, content_index, transcript, usage}`; `...failed` carries
    `error`. Transcription is asynchronous and may arrive before or
    after response events; assemble turns by `item_id`, never by
    arrival order alone.
  - Model audio: `response.output_audio_transcript.delta`
    `{response_id, item_id, output_index, content_index, delta}` and
    `...done` (same fields, `transcript` replaces `delta`; also emitted
    for interrupted/cancelled responses). The final assistant
    transcript also appears in `response.done` under
    `response.output[].content[]` parts of `type:"output_audio"`
    (`transcript` field).
- Usage accounting: usage exists ONLY on (a) `response.done` at
  `event.response.usage` — `{total_tokens, input_tokens,
  output_tokens, input_token_details: {text_tokens, audio_tokens,
  image_tokens, cached_tokens, ...}, output_token_details:
  {text_tokens, audio_tokens}}`; the reference states this corresponds
  to billing; `cached_tokens` is a subset of `input_tokens`, never
  additive — and (b) `conversation.item.input_audio_transcription.
  completed.usage` (ASR usage, billed at the ASR model's price; a
  union of `{type:"tokens", ...}` or `{type:"duration", seconds}`).
  Per-session spend MUST accumulate BOTH sources. `response.done` is
  always emitted (check `response.status`); `usage` is `null` in
  `response.created`.
- There is NO final usage-summary event at session end. The client
  MUST accumulate usage continuously, and End Session MUST wait for
  any in-flight `response.done` (optionally after sending
  `response.cancel`) BEFORE closing the peer connection, then flush
  accumulated evidence to the server, then tear down transport.
- `error` events are mostly recoverable; the session stays open. Every
  event has `event_id` and `type`; there is no ordering counter —
  order by arrival.
- Visual-context injection (verified against the Realtime client-events
  reference, 2026-12-03): camera and screen frames enter the live
  conversation via the `conversation.item.create` client event carrying
  a user message item whose `content[]` includes
  `{type: "input_image", image_url: "<base64 data URI>", detail}`.
  Realtime image constraints differ from the Responses API: PNG and
  JPEG only, and `detail` is one of `auto | low | high` where `auto`
  defaults to HIGH — frames MUST therefore set `detail: "low"`
  explicitly. The server acknowledges with `conversation.item.added`
  and `conversation.item.done`, or an `error` event. Creating an item
  does NOT trigger inference by itself.
- Response triggering: with the default Server VAD turn detection
  (`create_response: true`, `interrupt_response: true`), the server
  creates responses automatically at the end of user speech. Injected
  frame items are consumed on the next such turn. Frames MUST NOT be
  paired with per-frame `response.create` events; `response.create`
  exists (including out-of-band responses with `conversation: "none"`
  and an `input` array) and is used in exactly ONE documented place in
  this design — the AC3 greeting ruling below — so the per-session
  response count tracks spoken turns plus that single greeting, never
  frame count.
- Greeting trigger (operator ruling, resolves the critique question of
  run 01a23d34): Server VAD creates responses only after user speech,
  but AC3 requires the assistant to greet first. The client is
  therefore authorized to send EXACTLY ONE `response.create` per
  session, after the `oai-events` data channel opens and before any
  user speech, solely to produce AC3's unsolicited audible greeting.
  That response counts against the 60-response budget and the spend
  accumulator like any other. The prohibition on `response.create`
  stands everywhere else: frame injection, reconnect, retries, media
  recovery, End Session, evaluation, and every other flow.
- Bounded provider-side context (verified): the session accepts a
  `truncation` config — `"auto"`, `"disabled"`, or
  `{type: "retention_ratio", retention_ratio: 0.0-1.0, token_limits:
  {post_instructions: <max tokens>}}` — under which the server itself
  drops the oldest conversation messages once the post-instruction
  context exceeds the limit; the reference notes truncation reduces
  cached tokens on the next turn and retention-ratio amortizes that.
  This is the executable context ceiling; client-side bookkeeping does
  not shrink the server-side conversation. Targeted removal of
  individual stale items (e.g. old frames) is also verified:
  `conversation.item.delete {item_id}` acknowledged by
  `conversation.item.deleted` (error if the item is unknown).
- Per-response output cap (verified): session-level
  `max_output_tokens` accepts an integer 1-4096 or `"inf"` and bounds
  each assistant response inclusive of tool calls.

### 2.4 Carried-over binding facts (restated in full)

- The ten evaluation categories, each scored out of 10:

  | Category | Evaluation criteria |
  |---|---|
  | Presence | Participation and engagement |
  | Dress Code | Attire suitability for the context |
  | Body Language | Posture, gestures and observable movements |
  | Communication | Clarity, articulation, pace and filler words |
  | Conversation | Quality and relevance of responses |
  | Environment | Background, lighting and distractions |
  | Screen Content | Visible content, organization and relevance |
  | Screen Activity | Navigation, task execution and presentation |
  | Professionalism | Etiquette, language and preparedness |
  | Overall Performance | Combined assessment of the session |

- Report contract: overall score out of 100; ten category scores out
  of 10 (or an explicit insufficient-evidence flag per category); a
  session summary; strengths and weaknesses; specific timestamped
  observations; actionable recommendations.
- The fairness rules, which the evaluation prompt MUST contain
  verbatim, are exactly this sentence: "Evaluations must be
  evidence-based, avoid judgments about physical attractiveness,
  protected characteristics, personality or inferred emotions, and
  flag insufficient evidence."
- Pinned models (operator ruling, 2026-12-03; prices verified against
  developers.openai.com/api/docs/pricing on 2026-12-03, Standard tier,
  per 1M tokens). These are the defaults the code ships with; each is
  overridable via a documented environment variable, but the AC9
  calculation and all guardrails are computed on these defaults:
  - Live call: `gpt-realtime-2.1` — audio in $32.00 / out $64.00,
    cached audio in $0.40; text in $4.00 / out $24.00; image in
    $5.00, cached $0.50. Chosen over the mini for conversational and
    visual-reasoning quality; the model catalog confirms image input
    (vision) on the current lineup.
  - User-side transcription (ASR): `gpt-4o-mini-transcribe` —
    estimated $0.003 per audio minute.
  - Evaluation: `gpt-6.2-sol` — in $2.00 / out $10.00. Vision
    confirmed ("all latest models support text and image input").
    Chosen over `gpt-6.2-astra` ($8.00/$40.00) because the evaluation
    is a single bounded structured-output call where Sol's quality
    tier suffices and the margin against AC9 stays wide.
  - Pre-approved fallback: if measured 10-minute session spend
    exceeds $3.00, switching the live model to `gpt-realtime-2.1-mini`
    (audio $10.00/$20.00, image $0.80) via the environment variable
    is authorized without a new ruling; the README documents the
    switch.
- Pinned Realtime session configuration (operator ruling; these are
  the concrete executable ceilings — each shipped as the default and
  configurable via a documented environment variable):
  - `truncation: {type: "retention_ratio", retention_ratio: 0.8,
    token_limits: {post_instructions: 15000}}` — the provider-side
    context ceiling backing the 15K-token cost-basis assumption.
  - `max_output_tokens: 500` per assistant response.
  - Frame injection at `detail: "low"`, PNG or JPEG, no per-frame
    `response.create`.
  - One `response.create` per session for the AC3 greeting (the
    section 2.3 greeting ruling): sent once after the `oai-events`
    data channel opens, before user speech, and never from any other
    flow.
  - Client-enforced response budget: 60 responses per session
    (including the greeting response); on reaching it the session
    pauses with an on-screen notice and an end-session prompt.
  - Spend cutoff: the server-side spend accumulator auto-ends the
    session with a notice when the estimated session spend reaches
    $4.50 (configurable); this is the hard AC9 backstop independent
    of all other caps.
  - Evaluation call bounds: transcript input ≤6K text tokens, ≤48
    frames at `detail: "low"`, `max_output_tokens` ≤4K on the
    Responses call.
- AC9 cost basis for one 10-minute session at the defaults (the
  README MUST reproduce this calculation with the pricing snapshot
  date; the stated input bounds MUST be enforced in code as caps, so
  the estimate cannot be exceeded by unbounded growth):
  - Assumptions: at most 5 minutes of user speech and 5 minutes of AI
    speech at ~600 audio tokens per minute each; 5-second sampling on
    two streams = at most 240 fresh frames at ≤800 tokens per frame;
    ~40 model responses re-reading a conversation context capped at
    15K post-instruction tokens (enforced by the pinned `truncation`
    session config above), re-reads predominantly at the cached-input
    rate.
  - Fresh audio in: 3,000 × $32.00/M = $0.10. Audio out: 3,000 ×
    $64.00/M = $0.19. Fresh image in: 240 × 800 = 192,000 × $5.00/M
    = $0.96. Cached context re-reads: 40 × 15,000 = 600,000 ×
    $0.40/M = $0.24. Realtime subtotal ≈ $1.49.
  - ASR: 10 min × $0.003 = $0.03.
  - Evaluation (`gpt-6.2-sol`): input ≤30K tokens (transcript ≤6K
    text + ≤48 representative frames at `detail: "low"`, ≤500 tokens
    per frame) × $2.00/M = $0.06; output ≤4K × $10.00/M = $0.04.
    Subtotal $0.10.
  - Total ≈ $1.62 per full session; with a 2x safety factor on every
    assumption ≈ $3.24, inside the $5.00 AC9 bound. The 7-day $100
    key budget covers ~60 full sessions at the estimate.
  - Degenerate-session bound under the pinned caps: even at the full
    response budget (60 × 500 output tokens = 30,000 × $64.00/M =
    $1.92) with maximal frames ($0.96) and 60 cached context re-reads
    at the 15K ceiling ($0.36), the session stays near $3.50, and the
    $4.50 spend cutoff ends it before the AC9 bound regardless of how
    assumptions degrade.
- Frame sampling: default one frame per stream every 5 seconds,
  tunable 2–15 seconds with a hard per-session fresh-frame cap of 240
  (sampling stops with an indicator when reached, so a shorter
  interval cannot raise the cost basis), configurable and documented,
  AC9 calculation holding. In-context retention is governed by the
  pinned `truncation` session config (server-side), optionally
  assisted by `conversation.item.delete` of stale frame items; the
  evaluation call sends at most 48 representative frames at
  `detail: "low"`.
- Spend measurement: server-side estimates from logged token counts
  (the two Realtime usage sources above plus the evaluation call's
  `usage`) are sufficient; no billing-API reconciliation.
- Fail-closed usage accounting (operator ruling, resolves the review
  exhaustion of run 01a23d3e): the usage schema accepts ONLY the
  documented dimensions of the two verified usage shapes above —
  unknown dimension keys are rejected at validation, never
  accumulated. Cost estimation MUST be total: every accepted
  dimension has a configured price. If estimation nevertheless cannot
  price a usage record, the accumulator treats the session as having
  REACHED the spend cutoff (pause with a notice), never as free; a
  null, missing, or failed estimate MUST NOT evaluate to
  cutoff-not-reached. The AC9 backstop fails closed, always.
- Usage-submission transport (operator ruling, resolves the
  happy-gate hold of run 01a23d66): because the browser talks to the
  Realtime API directly, the server's AC9 accounting depends entirely
  on the client's usage submissions, so that route is idempotent and
  fail-closed. Every submission carries a deterministic idempotency
  key (session id plus a monotonically increasing per-session
  sequence number); the server deduplicates by key and replays the
  original accounting result for a duplicate, so a retry can never
  double-count. On a failed submission (network error, timeout, or
  non-2xx response) the client retries the SAME submission — same
  key, same payload — with short backoff, at most 2 retries. At most
  one submission may be unconfirmed at a time; if the retry budget
  exhausts with the submission still unconfirmed, the client treats
  the session as having REACHED the spend cutoff and pauses the live
  session through the existing pause overlay with a notice naming
  unconfirmed accounting, exactly as an unpriceable usage record
  does. Live activity never continues past one unconfirmed
  submission; unmetered operation is not a reachable state.
- Credential handling: `OPENAI_API_KEY` server-side only; browser
  authenticates to the Realtime API only with server-minted ephemeral
  credentials; the long-lived key never appears in the client bundle,
  client-visible responses, or the repository.
- Cost guardrails: configurable per-session duration cap (default 15
  minutes); per-session token/spend logging on the server.

## 3. Required change

1. Resolve review findings 1–6 (section 2.1) exactly, using the
   binding integration facts of sections 2.2 and 2.3 as the only
   source of API truth. Where this ticket marks nothing, the existing
   baseline behavior stands; do not rewrite working code for style.
2. Evaluation route hardening (finding 3): validate and bound all
   session-evidence input server-side with zod before provider
   invocation — transcript text length, evidence identifier length,
   timestamp sanity, frame counts; reject unknown properties
   (`additionalProperties: false` semantics at the API boundary).
3. Transcript integrity (finding 4): assemble turns from delta +
   completed/done events keyed by `item_id`; enforce the configured
   200-turn cap; enable user-side transcription at mint time (or via
   `session.update` immediately after `session.created`).
4. Lifecycle correctness (findings 2, 5): accumulate usage from both
   documented sources; End Session waits for in-flight
   `response.done`, flushes evidence to the server, receives
   acknowledgment, and only then closes the transport and navigates to
   evaluation; evaluation failures surface a retry control that reuses
   the preserved session evidence and never mints a new Realtime
   session. The retry control MUST be actionable: any in-flight or
   finishing guard set by End Session or a failed evaluation attempt
   is cleared when that attempt settles, so a subsequent retry can
   always dispatch. Track loss recovery MUST be complete: the pause
   overlay offers reacquisition of whichever inputs ended (invoking
   `getUserMedia`/`getDisplayMedia` again and replacing the dead
   track on its existing sender via `RTCRtpSender.replaceTrack`),
   and Reconnect becomes enabled exactly when all required inputs
   are live again — an ended track is never a dead end short of
   ending the session. Evaluation invocation serialization (operator
   ruling, resolves the critique hold of run 01a23d57): the server
   serializes evaluation attempts per session with an atomic
   in-process claim taken BEFORE the provider is invoked — a
   synchronous check-and-set on the session record, sufficient
   because the prototype is a single server process with an
   in-memory session store; no distributed lock is required or
   wanted. While an attempt is in flight, a concurrent or duplicate
   evaluation request for the same session never reaches the
   provider: it awaits and receives the in-flight attempt's result
   (or a 409 with the attempt's identity). A settled successful
   evaluation is cached against the session and replayed from the
   preserved evidence without re-invoking the provider. Only an
   explicit user-initiated retry after a FAILED settled attempt may
   take a new claim and invoke the provider again. Every provider
   invocation is accounted exactly once by the claim that authorized
   it.
5. Test coverage (finding 6), using the baseline's existing vitest
   setup: unit/integration tests over the session controller and
   server routes. Each enumerated case below is individually
   REQUIRED and individually review-held: the builder verifies each
   case before committing, and the review verdict binds to this
   list case by case. A case is satisfied only by a test that fails
   if its behavior regresses.
   - T1: session start gating.
   - T2: pause on input disconnect and reconnect-resume.
   - T3: duration-cap enforcement.
   - T4: evaluation route happy path with a mocked provider
     returning the documented raw Responses shape
     (message/output_text walk, refusal part, incomplete status).
   - T5: usage accumulation from `response.done` and transcription
     `completed` events.
   - T6: End Session flush-before-teardown ordering.
   - T7: evaluation retry reusing preserved evidence.
   - T8: evaluation retry remaining dispatchable after a failed
     attempt (the finishing guard clears).
   - T9: concurrent duplicate evaluation requests yielding exactly
     one provider invocation (the atomic claim).
   - T10: a settled successful evaluation replaying without
     re-invoking the provider.
   - T11: track-loss reacquisition followed by a successful resume.
   - T12: usage validation rejecting an unknown dimension key.
   - T13: an unpriceable usage record forcing the spend-cutoff
     pause (fail-closed accounting).
   - T14: a failed usage submission retried with the same
     idempotency key and the server accounting it exactly once on
     duplicate delivery.
   - T15: a usage submission unconfirmed after retry exhaustion
     forcing the spend-cutoff pause.
   - T16: reset and a second sequential session.
   - T17: frame sampling/recompression bounds.
   - T18: frame injection acknowledgment (section 3 item 7).
   - T19: the frame cap (section 3 item 7).
   - T20: the per-session response budget (section 3 item 7).
   - T21: the spend cutoff pausing the live session (section 3
     item 7).
   Tests mock the provider seam; no network calls in tests.
6. UI design pass — binding style section (this REPLACES the prior
   "no visual polish" guidance; visual conformance is review-held).
   The design language is "Rehearsal Dark": a dark, calm, restrained
   professional tool, specified exactly below. Where this section is
   silent, choose the quieter option.

   Tokens — defined ONCE as CSS custom properties and wired through
   the Tailwind theme; no raw hex values elsewhere in the code:
   - Canvas `#0B1220`; surface `#141C2E`; raised surface `#1B2537`.
   - Border `#263349`; strong border (secondary buttons, emphasis)
     `#35466B`.
   - Text primary `#E8EDF6`; secondary `#93A1B8`; tertiary (hints,
     metadata, section labels) `#5F6E87`.
   - Accent `#4F8CFF`, hover `#6B9EFF`; live/recording `#E5484D`;
     success `#2BC48A`; warning `#F5A524`. Each semantic color also
     has a subtle fill at 12% alpha for badges and icon wells.
   - The accent is the ONLY action color; success/live/warning appear
     only with their semantic meaning, never as decoration.

   Typography: `Inter, ui-sans-serif, system-ui, sans-serif` (system
   fallback; no webfont dependency). Body 16px/1.5; secondary 14px;
   captions/metadata 13px; page heading 32px, section heading 20px,
   both weight 600 with -0.01em to -0.02em letter-spacing. Section
   labels are 13px, weight 600, uppercase, 0.08em letter-spacing,
   tertiary color. Timer, scores, and timestamps use tabular numerals
   (`font-variant-numeric: tabular-nums`).

   Shape, spacing, states: 8px spacing scale. Cards: radius 10px,
   1px border, surface background — elevation is expressed with
   borders and background steps, NOT drop shadows. Buttons: radius
   8px, min height 40px, weight 500; primary = accent with white
   text; secondary = transparent with strong border; destructive
   (End Session) = live color. Status chips: pill radius, 13px text,
   7px status dot (success/warning/live); the live dot pulses
   (opacity, 2s). Every interactive element has a visible 2px accent
   focus ring (offset 2px); disabled = 45% opacity + `not-allowed`
   cursor. Transitions: 150ms ease-out on background/border-color
   only; no other motion.

   Prohibited (these are what separate a designed tool from slop):
   gradients as decoration; glassmorphism/backdrop blur; drop
   shadows on cards; emoji or decorative icons in UI chrome (inline
   SVG line icons at 1.4px stroke only); center-aligned paragraph
   text; more than one accent color; rounded-full buttons; skeleton
   shimmer; animation beyond the pulse and 150ms transitions above.

   Shared chrome: every screen has a 56px top app bar (bottom
   border) with the product wordmark left (22px rounded accent glyph
   + 15px/600 name) and contextual metadata or the session timer
   right.

   Landing: single centered column, max width 560px; 32px heading +
   secondary-text subtitle; one check card per requirement (camera,
   microphone, screen share, consent) — each a horizontal card with
   a 36px icon well (success-subtle fill when ready), title +
   device/detail line, and a right-aligned state ("Ready" with
   success dot, or an accent text-button action such as "Share
   screen"); consent is a checkbox card with the analysis
   disclosure. Below: full-width primary Start Session button,
   visibly disabled until all four pass, with a tertiary-text hint
   line explaining why.

   Live Session: app bar shows the pulsing live dot + elapsed timer
   pill. Stage grid: camera feed as the dominant 16:9 tile; right
   column (~320px) stacks the shared-screen preview tile and the AI
   participant tile (accent voice-activity bars + "AI interviewer"
   label with speaking/listening state). Tiles: card radius/border,
   in-tile bottom-left label tags on a dark scrim. Bottom control
   bar (top border, full width): input status chips left (Camera /
   Microphone / Screen, each with its status dot), destructive End
   Session button right. Input loss: the affected chip turns
   warning, and a pause overlay on the stage offers
   reconnect-or-end.

   Results: header row with an overall-score ring (SVG progress ring
   in accent on raised-surface track, 32-36px tabular score + "of
   100") beside a one-line verdict heading and summary paragraph.
   Uppercase section labels divide: Category scores — a 5-column
   grid (responsive) of ten cards, each with 13px secondary label,
   22px tabular score + "/10", and a 3px accent progress bar;
   insufficient-evidence categories show a warning-subtle badge
   instead of a score. Strengths & weaknesses — two side-by-side
   panels with success/warning bullet dots. Timestamped
   observations — a left-ruled timeline, accent tabular timestamps.
   Recommendations — a single panel list. Footer: primary Start New
   Session + secondary Copy Report.

   A reference mock of all three screens exists at
   `.tmp/design-mock/index.html` for the operator; it is provenance
   only — this section is the binding specification.
7. Live visual-context path (resolves the planning-gate defects of
   run 01a23ccf): sampled camera and screen frames are recompressed to
   JPEG, injected with `conversation.item.create` as user message
   items (`input_image`, `detail: "low"`), acknowledged via
   `conversation.item.added`/`done`, and consumed by the model on the
   next VAD-triggered turn — no per-frame `response.create`. The
   session is minted with the pinned `truncation`,
   `max_output_tokens`, and VAD configuration of section 2.4; the
   response budget, frame cap, and spend cutoff are enforced in the
   session controller. Test cases T18–T21 of section 3 item 5 cover
   frame injection acknowledgment, the frame cap, the response
   budget, and the spend cutoff.
8. README update: the pinned models and their override environment
   variables, the AC9 cost calculation from section 2.4 reproduced
   with its pricing snapshot date, the pre-approved mini fallback
   switch, configuration (sampling interval, frame caps, turn cap,
   duration cap), run commands, and a short architecture overview;
   document the style tokens in one short section.

## 4. Acceptance criteria

Acceptance authority (operator ruling, resolves the clarification of
run 01a23d5f): the committed, offline-verifiable acceptance authority
for every criterion below is the mocked test suite of section 3 item 5
plus the deterministic checks (lint, build, repository scan). For the
inherently live criteria — AC3 (audible greeting), AC4 (live visual
references), AC9 (real-session cost) — the pipeline verifies their
MECHANICS offline: the greeting `response.create` fires exactly once
at the documented point, the frame-injection payload/acknowledgment
flow matches the pinned events, the configured caps and the pinned
pricing snapshot drive the cost math. Live-session validation of
those three criteria is performed by the operator after delivery and
is NOT committed evidence: no live-call artifact, recording, or
provider response is committed to the repository, ever (it would be
non-deterministic, unreviewable, and a data-handling liability).

1. [ ] From a fresh checkout of `products/video-call-evaluation/`,
   following only its README with only `OPENAI_API_KEY` set, the app
   builds and serves locally.
2. [ ] Start Session is inert until camera, microphone, and screen
   sharing are all active and consent is acknowledged; disabling any
   one input on the landing screen keeps the session unstartable.
3. [ ] After session start, the AI greets the user by voice without any
   user utterance first, and responds conversationally to user speech.
4. [ ] During a session, the AI demonstrably references at least one
   observable fact from the camera feed and at least one from the
   shared screen.
5. [ ] Disconnecting any required input mid-session pauses the session
   and surfaces a reconnect-or-end prompt; reconnecting resumes.
6. [ ] End Session produces a Results screen containing: an overall
   score out of 100, all ten category scores out of 10 (or an explicit
   insufficient-evidence flag per category), a session summary,
   strengths and weaknesses, at least three timestamped observations,
   and at least three actionable recommendations.
7. [ ] The evaluation prompt contains the fairness exclusions verbatim,
   and a category with no supporting evidence in the session record is
   flagged rather than scored.
8. [ ] The long-lived API key is absent from the client bundle, all
   client-visible responses, and every file in the repository; the
   browser authenticates to the Realtime API only with server-minted
   ephemeral credentials.
9. [ ] One complete 10-minute session, including its evaluation report,
   costs at most 5 USD as measured by the server-side spend logging.
10. [ ] Start New Session on the Results screen returns to the landing
    screen and a second full session completes in the same server
    process.
11. [ ] Review findings 1–6 of section 2.1 are each demonstrably
    resolved: no code path reads a top-level `output_text` from raw
    Responses JSON; no code references `sequence` or `usage_semantics`
    or a top-level per-event `usage`; evidence input is bounded and
    validated; transcripts are assembled by `item_id` with the turn
    cap enforced and user transcription enabled; End Session flushes
    before teardown; evaluation retry reuses preserved evidence.
12. [ ] The test suite of section 3 item 5 exists, runs via
    `npm test` with no network access, and passes; each enumerated
    case T1–T21 has at least one test that fails if its behavior
    regresses.
13. [ ] All three screens conform to the "Rehearsal Dark" style
    section: the exact color tokens are defined once and used
    throughout, the specified layouts/states are implemented, every
    interactive element has a visible focus ring and a distinct
    disabled state, and the timer/scores use tabular numerals.
14. [ ] `npm run lint` (type check) and `npm run build` pass from the
    product directory.
15. [ ] The shipped defaults are exactly the pinned models of section
    2.4 (`gpt-realtime-2.1`, `gpt-4o-mini-transcribe`, `gpt-6.2-sol`),
    each overridable only via its documented environment variable, and
    the AC9 cost-basis input bounds (frame counts, frame detail, the
    pinned `truncation` session config, per-response
    `max_output_tokens`, the response budget, the spend cutoff, turn
    cap, duration cap) are enforced in code, not merely documented.

## 5. Out of scope

- User accounts, authentication, or any persistence beyond the single
  in-memory session (no database, no stored recordings).
- Deployment, hosting, TLS, or domain setup; local run only.
- Any avatar, synthetic face, or video rendering for the AI
  participant.
- Multi-party calls, recording export, or session replay.
- Fact-check grounding against an external repository.
- Mobile layouts, accessibility beyond the focus/disabled states
  specified above, and internationalization.
- Model fine-tuning, provider abstraction layers, or support for any
  AI platform other than OpenAI.
- Rewriting baseline code that no finding or style requirement
  touches.

## 6. Permitted new dependencies

The baseline's existing dependency set (`next`, `react`, `react-dom`,
`zod`, `typescript`, `@types/*`, `vitest`) is ratified. Additionally
permitted:

- `openai` (official SDK) for server-side calls if the builder prefers
  it over raw fetch (the integration facts above bind either way).
- `tailwindcss` (+ its standard PostCSS/autoprefixer toolchain) for
  the style section.
- Transitive dependencies of the above as resolved by the lockfile.
- Browser-native `getUserMedia`, `getDisplayMedia`, and WebRTC APIs;
  no third-party video-call SDK. No other runtime dependencies.
