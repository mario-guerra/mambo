# MAMBO-10-01 — AI video call and evaluation prototype

**Sprint:** program 10 / W1 · **Priority:** P0 · **Effort:** L ·
**Status:** PROPOSED

**Depends on:** none. Touches only the new product directory
`products/video-call-evaluation/` inside this repository; no MAMBO
factory code changes (no file outside that directory is created,
modified, or deleted).

**Spec basis:** this ticket is the sole binding authority for the
builder; every binding fact is stated in full below. The client
assignment document `video_call_ai_prototype.md` (received 2026-12-02)
and the recorded meeting transcript `2026-12-02_14-58-47.md` are
provenance only: they explain where these requirements came from, are
retained outside the repository, and impose no obligation on the
builder. Nothing in this ticket requires consulting them.

## 1. Why

The client has commissioned a working prototype: a web application
where a user joins a live video call with an AI agent that sees them,
hears them, watches their shared screen, converses naturally, and
produces an evidence-based performance scorecard when the session ends.
The client's stated evaluation target is the build process itself, not
product polish ("we are not looking for this product... we are looking
for how you built it", transcript seq 85-87). The deliverable is a
repository plus an optional one-to-two-minute explainer video.

Hard constraints from the interview:

- AI platform is OpenAI, standard public endpoint, one provided API key
  (transcript seq 34-41).
- The key is valid for seven days with a 100 USD budget, all platform
  models available (transcript seq 37, 94-97). Schedule and spend are
  therefore both bounded.
- The AI participant is audio-only; no avatar or synthetic face
  (transcript seq 69-72).
- The user must see their own camera feed and a preview of their shared
  screen (transcript seq 73-77).

## 2. Verified facts

- Greenfield: no code or scaffolding exists for this project as of
  2026-12-02; the directory `products/video-call-evaluation/` does not
  exist at the pinned base commit. Every claim in this ticket about
  required behavior is stated here in full, not derived from code.
- The three screens are Landing, Live Session, and Results, specified
  item by item in section 3 below.
- The ten evaluation categories, each scored out of 10, are:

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

  The evaluation draws on all relevant observable information across
  the three input streams: audio, camera video, and shared screen.
- The evaluation report contract is: an overall score out of 100;
  the ten category scores out of 10 (or an explicit
  insufficient-evidence flag per category); a session summary;
  strengths and weaknesses; specific timestamped observations; and
  actionable recommendations.
- The fairness rules, which the evaluation prompt MUST contain
  verbatim, are exactly this sentence: "Evaluations must be
  evidence-based, avoid judgments about physical attractiveness,
  protected characteristics, personality or inferred emotions, and
  flag insufficient evidence."
- Ephemeral credential minting (verified live against the GA API on
  2026-12-04, re-verified 2026-12-06): the server mints browser
  credentials with `POST https://api.openai.com/v1/realtime/client_secrets`
  (`Authorization: Bearer` the server-side `OPENAI_API_KEY`), sending a
  `session` object of `type: "realtime"` naming the pinned realtime
  model. The response carries a top-level `value` — the short-lived
  `ek_…` ephemeral secret — plus `expires_at` (unix seconds; observed
  lifetime exactly 600 seconds with the default mint payload) and the
  echoed `session`. Reference:
  https://platform.openai.com/docs/api-reference/realtime-sessions/create-client-secret
  (GA Realtime API, retrieved 2026-12-04). The browser then opens
  WebRTC with `POST https://api.openai.com/v1/realtime/calls`,
  `Authorization: Bearer ek_…`, `Content-Type: application/sdp` (SDP
  offer in the body; 201 response carries the SDP answer; verified
  live 2026-12-04). The ephemeral secret is the only credential the
  browser ever holds.
- Provider usage payloads are provider-owned: the GA API adds additive
  fields over time (verified 2026-12-04: `response.done` usage carries
  `cached_tokens_details` and `reasoning_tokens` subfields absent from
  older documentation). Validation of provider-owned payloads MUST
  tolerate unknown additive fields while still failing closed on
  absent, null, or malformed priced fields; strict/closed schemas are
  forbidden on payloads this product does not own.

Binding implementation rulings (operator, 2026-12-03), resolving every
open design decision so no discovery work remains:

- Delivery target: the prototype is built inside this repository (the
  repository this ticket was submitted from and pinned against), on the
  work branch the factory creates from the pinned base commit, entirely
  within the new top-level directory `products/video-call-evaluation/`.
  No separate repository is created. The application MUST be fully
  self-contained within that directory (its own `package.json`,
  lockfile, README, and configuration; no references to files outside
  it) so it can later be extracted to a standalone repository
  unchanged. "No MAMBO factory code changes" means exactly: no file
  outside `products/video-call-evaluation/` is created, modified, or
  deleted.
- Models and pricing are pinned (operator ruling, 2026-12-06,
  superseding the earlier delegation): the live call uses realtime
  model `gpt-realtime-2.1` (approved fallback
  `gpt-realtime-2.1-mini`), input transcription uses
  `gpt-4o-mini-transcribe`, and the evaluation uses `gpt-6.2-sol`.
  Each is overridable only via the environment variables
  `REALTIME_MODEL`, `ASR_MODEL`, and `EVALUATION_MODEL`, which MUST
  reject values other than the pinned model (and, for
  `REALTIME_MODEL`, its approved fallback). The AC9 pricing source is
  https://openai.com/api/pricing/ retrieved 2026-12-03; that snapshot
  pins, in USD per 1,000,000 tokens: realtime text input 0.40, cached
  text input 0.10, text output 1.60, audio input 32, audio output 64,
  image input 1.00, and transcription input 6. The evaluation call
  (`gpt-6.2-sol` via the Responses API) is priced from the same
  snapshot at text input 0.40 and text output 1.60 USD per 1,000,000
  tokens; no cached-input rate applies because the evaluation is a
  single uncached request. The evaluation token budget is pinned:
  output is capped at 4,000 tokens (sent as the request's output
  token cap), and input is bounded by the evidence contract — the
  conversation transcript evidence is capped at 6,000 UTF-8 bytes and
  at most 48 sampled frames are attached as `input_image` content at
  low detail. The README MUST name all three models and show the AC9
  cost calculation at exactly these prices with this snapshot date,
  including the worst-case evaluation cost at these caps.
- Frame sampling default: one frame per stream (camera and shared
  screen) every 5 seconds. The builder may tune the interval between
  2 and 15 seconds and cap per-session frame counts, provided the AC9
  calculation still holds and the chosen values are configurable and
  documented in the README.
- Spend measurement for AC9: server-side estimates computed from
  logged token counts (Realtime API usage events where available plus
  the evaluation call's reported usage) are sufficient. No
  reconciliation against the OpenAI usage dashboard or billing API is
  required.
- Spend cutoff (operator ruling, 2026-12-06): the enforced
  per-session spend cutoff is 4.50 USD, computed server-side from the
  accumulated accounted usage across every priced dimension at the
  pinned rates — realtime audio/text/image input and output,
  transcription, and every evaluation attempt including manual
  retries. The 0.50 USD headroom under AC9's 5.00 USD maximum absorbs
  in-flight overrun, which is bounded by the per-response output
  token cap and the evaluation output token cap, so the session total
  cannot exceed 5.00 USD. When accounted cost reaches or exceeds the
  cutoff during a live call, the application MUST immediately pause
  the session exactly as in the AC5 pause flow (stop capture, close
  the provider connection, surface a visible "spend cutoff" pause
  reason); no further billable provider call of any kind — realtime
  reconnect, evaluation, or evaluation retry — is permitted for that
  session, the retained evidence remains viewable, and the Results
  screen states that the cutoff was reached. If any usage report is
  missing, null, or unpriceable, cost is treated as unavailable and
  the cutoff is treated as reached (fail-closed); unpriceable usage
  is never treated as zero cost. An evaluation attempt in flight when
  the cutoff is crossed completes and its usage is accounted, but no
  subsequent attempt may start.
- Spend ceiling removal (operator ruling, 2026-12-06, supersedes the
  fixed bounds above): the operator (operator/mario-guerra) directed
  that the per-session spend ceiling be removed from their deployment.
  The 4.50/5.00 USD values remain the code defaults, but both are now
  operator-configurable via `SPEND_CUTOFF_USD` and
  `RESERVATION_CEILING_USD`; the operator's deployment sets both to
  100000 USD (effectively uncapped). The accounting, reservation, and
  fail-closed unpriceable-usage machinery is retained unchanged as
  telemetry and correctness guards — only the dollar bounds moved.
- Live-spend bounds and reservations (operator ruling, 2026-12-06):
  a "bounded live interval" is one continuous realtime connection
  segment, ended by the AC5 pause flow when the configurable
  per-session duration cap (section 3 item 7, default 15 minutes) is
  reached. The ephemeral credential's 600-second validity governs
  connection establishment only and never forces a teardown; the
  credential-expiry ruling below is unchanged. Per-dimension maxima
  at the pinned rates: (a) realtime audio input is tokenized at the
  pricing snapshot's temporal density of 600 audio tokens per minute
  of 24 kHz pcm16 (10 tokens/second), so microphone accrual per
  interval is at most cap_seconds x 10 audio tokens (9,000 tokens =
  0.288 USD at the default cap); (b) input transcription consumes
  only server-VAD-committed session audio and is bounded by the same
  density at the pinned 6 USD per million tokens (0.054 USD at the
  default cap); (c) every camera or shared-screen frame is submitted
  as `input_image` content with `detail` fixed to `low` after
  client-side downscale to at most 1024x1024, which the provider
  bills at the flat low-detail base of 85 image tokens per frame
  regardless of source resolution; per-interval frame count is
  bounded by the configured sampling interval and stream count (360
  frames = 30,600 image tokens = 0.0306 USD at the defaults); (d) the
  1,000-token assistant response cap is enforced by the GA realtime
  session field `max_output_tokens` set to 1000 at session
  configuration and asserted against the `session.created` or
  `session.updated` echo — if the echo does not carry 1000 the
  application MUST tear down before any response is generated
  (fail-closed), the application never issues a `response.create`
  override, and the provider serializes responses (at most one active
  response per session), so in-flight output exposure is exactly one
  response of at most 1,000 output tokens. Reservation admission
  rule: with A the accounted cost from usage events at pinned rates
  and O the sum of outstanding reservations, a billable operation may
  start only if A is below the 4.50 USD cutoff and A + O + R_op is at
  most 5.00 USD. Reservations are computed at session start from the
  configured caps: R_response = worst-case uncached context rebill
  (cap_seconds x 10 audio tokens, plus all permitted frame tokens,
  plus at most 4,000 text tokens, at pinned input rates) plus 1,000
  all-audio output tokens; R_transcription = the transcription
  interval ceiling; R_evaluation = the capped evaluation input plus
  output (about 0.01 USD). At the defaults these are at most 0.40,
  0.06, and 0.01 USD, so O never exceeds the 0.50 USD headroom; and
  because admission binds directly on the 5.00 USD total, no
  permitted configuration of the duration cap or sampling interval
  can break AC9's maximum. Measured usage events remain the sole
  accounting authority; reservations only gate admission, and the
  fail-closed rule above governs any divergence.
- Credential-expiry behavior (operator ruling, 2026-12-06): the
  ephemeral credential authorizes connection establishment only. The
  application MUST treat it as single-use: it is consumed by the SDP
  exchange that starts the call and MUST NOT be persisted, reused, or
  proactively renewed mid-session; no renewal is scheduled at the
  600-second boundary while the connection is healthy. This ticket
  relies on no session-survival guarantee past credential expiry: if
  the provider terminates the call or the connection drops at any
  time — including at or after the 600-second boundary — the session
  enters the same paused state as any mid-session input loss
  (section 3 item 3 and AC5) with the reconnect-or-end prompt.
  Reconnect mints a fresh ephemeral credential server-side,
  establishes a new provider call, and supplies the application's
  retained conversation transcript as context for continuity. A mint
  or reconnect failure returns the user to the same paused prompt
  with retry available; it never ends the session silently and never
  falls open.
- Evaluation-failure recovery (operator ruling, 2026-12-06): End
  Session stops all media capture and retains the session evidence
  (transcript and sampled-frame observations) in memory for the life
  of the session record. If the evaluation request fails, times out
  (request timeout pinned at 60 seconds), or returns a payload that
  fails report validation, the Results screen MUST present an
  explicit failed-evaluation state showing the failure category, a
  Retry Evaluation control, and a Start New Session control. Retry
  re-invokes the evaluation from the retained in-memory evidence;
  each retry is a new accounted attempt priced like any provider
  invocation and is permitted only while the session's spend cutoff
  has not been reached. Start New Session returns to Landing and
  discards the retained evidence. Retries are manual only — no
  automatic retry — and no partial or unvalidated report is ever
  rendered (report validation fails closed).
- Microphone transport and speech correlation (verified live,
  operator, 2026-12-06): the WebRTC call established by the
  `POST /v1/realtime/calls` SDP exchange carries the user's
  microphone as a standard WebRTC audio track on the peer connection.
  The provider's server-side voice-activity detection consumes that
  track and generates assistant audio responses; the operator
  verified this live on 2026-12-06 in a running session where the
  assistant responded to spoken user input. End-to-end correlation is
  observable on the data channel: each user utterance produces a
  `conversation.item.input_audio_transcription.completed` event
  carrying the user-speech transcript, followed by a `response.done`
  event carrying the assistant reply and its usage. This is the
  pinned, provider-supported executable path for AC3; microphone
  transmission and bidirectional voice conversation are unconditional
  requirements, and no implementation branch may defer this wire
  contract or substitute a verification-findings commit for a
  working implementation.
- Usage-measurement events (verified 2026-12-04): server-side spend
  logging consumes the usage carried on realtime `response.done`
  events and `conversation.item.input_audio_transcription.completed`
  events, plus the evaluation response's reported usage. These
  payloads are provider-owned and subject to the additive-fields
  tolerance rule above.
- Concurrency authority (operator ruling, 2026-12-06): all
  exactly-once and replay-safety claims are serialized in-process,
  per session, inside the single server process's in-memory session
  record. Client usage submissions carry an idempotency key (session
  id plus a monotonic per-session sequence) and are confirmed
  individually; evaluation attempts are keyed by a per-attempt
  identity so retries never double-count. No distributed or
  cross-process mechanism is authorized or required.
- Acceptance authority (operator ruling, 2026-12-06): every acceptance
  criterion names its verifier. AC1, AC2, AC7, AC8, and AC10 are
  verified by the committed offline test suite and deterministic
  checks, with every provider seam faked offline. The inherently live
  criteria AC3, AC4, AC5, AC6, and AC9 are split: their mechanics
  (state transitions, render contract, spend accounting, report
  shape) are verified by the committed offline suite, and their live
  validation is explicitly assigned to the operator, Mario Guerra
  (`operator/mario-guerra`), who accepts them by executing the
  README's "Live validation" checklist — which the README MUST
  contain, with one numbered step per live criterion naming the
  expected observable outcome — against a locally served build with
  a real `OPENAI_API_KEY`. The committed deliverable for this ticket
  is exactly: the application, its offline test coverage, and the
  README live-validation checklist. The live execution of that
  checklist is operator post-commit validation: it is required for
  the operator's final acceptance of the delivered product but occurs
  outside the pipeline and is NOT a merge-gating criterion — the
  factory's gates verify only the offline-verifiable halves of every
  criterion. Committed live-call artifacts (recordings, real
  transcripts, captured provider payloads, real usage logs) are
  forbidden in the repository; operator acceptance is recorded in the
  run's evidence, never as committed files.
- Design language (binding, operator ruling, 2026-12-06): "Rehearsal
  Dark". Every color is defined exactly once as a CSS custom property
  in a single global stylesheet and referenced only through the
  styling layer; no raw UI hex value appears anywhere else. Tokens:
  background `#0a1018`, surface `#11192a`, raised surface `#17233a`,
  border `#2a3a52`, text `#e7edf6`, muted text `#8da0bd`,
  accent/success `#4fd1a5` (on-accent contrast `#072017`), danger
  `#e0665f`, warning `#d8a94c`. Typography: Inter with a system-ui
  sans fallback; IBM Plex Mono with a ui-monospace fallback; tabular
  numerals for timers and scores. An 8px spacing rhythm; radii of
  4/8/12px; 120ms ease transitions; visible focus rings and explicit
  disabled states on all interactive controls. No decorative
  gradients, no glass or backdrop blur, and no component library —
  Tailwind utilities over the token set only.
- Dependency clarification: the permitted-dependency list in section 6
  bounds runtime application dependencies. Development-time type
  packages (`@types/*`), the TypeScript compiler, and tooling that the
  chosen framework's standard scaffold requires are permitted without
  further approval. Node.js LTS; the built-in Node test runner (or the
  chosen framework's bundled test tooling) for any automated tests; no
  additional test frameworks.

## 3. Required change

1. Create the new top-level directory `products/video-call-evaluation/`
   containing a self-contained web application with exactly three
   screens: Landing, Live Session, and Results, as specified in items
   2, 3, and 5 of this section.
2. Landing screen: a Start Session control gated on (a) camera
   permission granted and stream active, (b) microphone permission
   granted and stream active, (c) screen sharing active, and (d) an
   explicit consent acknowledgment for AI analysis. The session MUST
   NOT start while any of the four is missing.
3. Live Session screen: the user's live camera feed, an audio-only AI
   participant tile, a shared-screen preview, per-input status
   indicators, a session timer, and an End Session control. If any
   required input disconnects mid-session, the session pauses and the
   user is prompted to reconnect or end.
4. Realtime AI agent: bidirectional voice conversation using the
   OpenAI Realtime API over WebRTC. Camera and shared-screen frames are
   sampled on a fixed interval and supplied to the model as visual
   context so the agent can ask contextual questions about what it sees
   and hears, ask follow-ups, and maintain conversation context for the
   whole session.
5. Evaluation pipeline: on End Session, session evidence (conversation
   transcript plus sampled-frame observations with timestamps) is sent
   to an OpenAI reasoning model which produces the report defined in
   section 2 above: overall score out of 100,
   the ten category scores out of 10 from the section 2 table, a
   session summary,
   strengths and weaknesses, timestamped observations, and actionable
   recommendations. The evaluation prompt MUST encode the fairness
   rules verbatim (evidence-based only; no judgments on physical
   attractiveness, protected characteristics, personality, or inferred
   emotions; categories with insufficient evidence are flagged, not
   scored).
6. Credential handling: the provided API key is read from the
   `OPENAI_API_KEY` environment variable on the server side only. The
   browser receives short-lived ephemeral Realtime session credentials
   minted by the server. The long-lived key never appears in the client
   bundle, client-visible network responses, or the repository.
7. Cost guardrails: a configurable per-session duration cap (default 15
   minutes), a fixed frame-sampling interval chosen to keep a
   10-minute session within the AC9 spend bound, and per-session token
   or spend logging on the server so budget burn-down against the
   100 USD ceiling is observable.
8. A README covering setup, required environment variables, run
   commands, and a short architecture overview suitable as the spine of
   the explainer video.

## 4. Acceptance criteria

Verification scope (per the acceptance-authority ruling in section 2):
criteria 1, 2, 7, 8, and 10, and the offline-verifiable mechanics of
criteria 3, 4, 5, 6, and 9, are verified by the committed offline test
suite and deterministic checks, and those verifications gate the
factory pipeline. The live halves of criteria 3, 4, 5, 6, and 9 are
operator post-commit validation via the README "Live validation"
checklist and do not gate the pipeline.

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
   shared screen (proves both visual streams reach the model).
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

## 5. Out of scope

- User accounts, authentication, or any persistence beyond the single
  in-memory session (no database, no stored recordings).
- Deployment, hosting, TLS, or domain setup; local run only.
- Any avatar, synthetic face, or video rendering for the AI participant
  (explicitly declined by the client, transcript seq 69-72).
- Multi-party calls, recording export, or session replay.
- Fact-check grounding against an external repository (the SOLO
  protocol scenario floated in transcript seq 57-66); the generic
  contextual-interview scenario in the assignment document is the
  deliverable. Grounded scoring is a candidate follow-up ticket.
- Mobile layouts, accessibility audits, internationalization, and
  visual polish beyond the binding "Rehearsal Dark" design-language
  ruling in section 2 (client guidance: prototype-level polish,
  transcript seq 84).
- Model fine-tuning, provider abstraction layers, or support for any
  AI platform other than OpenAI.

## 6. Permitted new dependencies

Greenfield product directory; the permitted stack is exhaustive:

- `next` (React, TypeScript) as the application framework, or `vite` +
  `react` + `typescript` if the builder prefers; one of the two, not
  both.
- `openai` (official SDK) for server-side API calls and ephemeral
  Realtime session minting.
- `tailwindcss` for styling.
- `zod` for validating the evaluation model's structured report output.
- Transitive dependencies of the above as resolved by the package
  manager lockfile.
- Browser-native `getUserMedia`, `getDisplayMedia`, and WebRTC APIs for
  all media capture and transport; no third-party video-call SDK.
