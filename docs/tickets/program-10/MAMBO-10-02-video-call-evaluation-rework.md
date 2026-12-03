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
  minutes. A current documented realtime model is `gpt-realtime-2.1`
  (the builder chooses per the model-selection ruling below).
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
- Model selection is delegated to the builder: one current Realtime
  model and one current reasoning-capable model, chosen to satisfy AC9
  at published prices; the README MUST name both and show the AC9 cost
  calculation (pricing snapshot date included).
- Frame sampling: default one frame per stream every 5 seconds,
  tunable 2–15 seconds with per-session frame caps, configurable and
  documented, AC9 calculation holding.
- Spend measurement: server-side estimates from logged token counts
  (the two Realtime usage sources above plus the evaluation call's
  `usage`) are sufficient; no billing-API reconciliation.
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
   session.
5. Test coverage (finding 6), using the baseline's existing vitest
   setup: unit/integration tests over the session controller and
   server routes covering — session start gating; pause on input
   disconnect and reconnect-resume; duration-cap enforcement;
   evaluation route happy path with a mocked provider returning the
   documented raw Responses shape (message/output_text walk, refusal
   part, incomplete status); usage accumulation from `response.done`
   and transcription `completed` events; End Session flush-before-
   teardown ordering; evaluation retry reusing preserved evidence;
   reset and a second sequential session; frame
   sampling/recompression bounds. Tests mock the provider seam; no
   network calls in tests.
6. UI design pass — binding style section (this REPLACES the prior
   "no visual polish" guidance; visual conformance is review-held):
   - Design language name: "Rehearsal Dark". Dark, calm, professional;
     no gradients as decoration, no emoji in UI chrome, no stock
     illustration.
   - Tokens (exact values, exposed as CSS custom properties and wired
     through the Tailwind config): canvas `#0B1220`; surface
     `#141C2E`; raised surface `#1B2537`; border `#263349`; text
     primary `#E8EDF6`; text secondary `#93A1B8`; accent (actions,
     focus) `#4F8CFF`; live/recording `#E5484D`; success `#2BC48A`;
     warning `#F5A524`.
   - Typography: `Inter, ui-sans-serif, system-ui, sans-serif` (no
     webfont dependency; system fallback acceptable); body 16px/1.5;
     secondary 14px; headings 20/24/32px at weight 600; tabular
     numerals for the timer and scores.
   - Shape and spacing: 8px spacing scale; cards radius 10px, border
     1px solid the border token; buttons radius 8px, 40px min height;
     visible focus ring (2px accent) on every interactive element;
     disabled state at 45% opacity with `not-allowed` cursor.
   - Landing: single centered column (max width 560px) on canvas;
     one card per device check (camera, microphone, screen share,
     consent) each with a clear ready/not-ready state; Start Session
     as the single primary (accent) action, visibly disabled until all
     four checks pass.
   - Live Session: camera feed as the primary tile; shared-screen
     preview and the audio-only AI tile (with a simple voice-activity
     indicator) as secondary tiles; per-input status chips; session
     timer (tabular numerals); a fixed bottom control bar holding End
     Session (live/recording color) and status; a pause overlay with
     reconnect-or-end actions when an input drops.
   - Results: an overall-score hero (score out of 100); a responsive
     grid of ten category cards each showing score out of 10 or an
     insufficient-evidence badge (warning token); summary, strengths/
     weaknesses, timestamped observations, and recommendations as
     clearly separated sections; Start New Session as the primary
     action.
7. README update: models chosen + AC9 cost calculation, configuration
   (sampling interval, frame caps, turn cap, duration cap), run
   commands, and a short architecture overview; document the style
   tokens in one short section.

## 4. Acceptance criteria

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
    `npm test` with no network access, and passes; each listed
    behavior has at least one test that fails if the behavior
    regresses.
13. [ ] All three screens conform to the "Rehearsal Dark" style
    section: the exact color tokens are defined once and used
    throughout, the specified layouts/states are implemented, every
    interactive element has a visible focus ring and a distinct
    disabled state, and the timer/scores use tabular numerals.
14. [ ] `npm run lint` (type check) and `npm run build` pass from the
    product directory.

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
