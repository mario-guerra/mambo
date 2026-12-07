# Rehearsal — AI video-call evaluation

A bounded, server-validated, fail-closed Realtime video-call rehearsal
product. A participant practices a live, camera + screen-share + microphone
session with an AI partner; the server mints short-lived Realtime
credentials, the browser runs WebRTC directly against OpenAI, and bounded
evidence (transcript + a capped set of JPEG frames) is finalized server-side
and evaluated exactly once per attempt.

## Provenance: built by MAMBO

> **This product was mostly built by [MAMBO](../../README.md), the AI
> software factory in this repository**, executing ticket `MAMBO-10-01`
> with mid-tier coding models under the factory's gates (offline test
> suite, lint, build, adversarial review). It is both a product and a
> live data point on what a governed agent pipeline can and cannot do
> today.

**What the factory produced autonomously.** The architecture you'll find
below — capability-authenticated routes, reservation-backed fail-closed
spend accounting, strict Zod contracts at every boundary, an append-only
evidence store with monotonic sequencing, a DOM-free adapter-injected
session controller, and an offline suite of 200+ tests — was designed,
implemented, and verified by factory runs with every gate green at
landing. No human wrote this code.

**Where it fell short, honestly.** The first live run against the real
provider failed, and roughly a dozen human-directed fix commits followed
(see `git log` for this directory). Every one of them was at a seam the
offline gates stub by design:

- Next.js gives each API route its own module graph, so the in-memory
  store silently fractured across routes (fixed with a `globalThis`
  singleton).
- Remote agent audio was wired to WebRTC but never attached to an
  audio sink — the agent was silent.
- The models wrote against beta-era Realtime API shapes: stale event
  names (`response.audio_transcript.*` vs the GA
  `response.output_audio_transcript.*`), stale content types, and item
  ids over the provider's 32-character cap. Gates can't catch training
  data that has drifted from the live API.
- Live-only evidence failures: transcript turns completing out of
  registration order, text-dense screen frames exceeding the byte cap,
  an internal field leaking through TypeScript structural typing into a
  strict schema, and un-awaited periodic flushes racing each other.
- The planner derived a per-session spend ceiling from a budget remark
  that the operator never ratified, which paused a live demo.

**What we learned.** Green offline gates are necessary but nowhere near
sufficient: every stubbed seam needs a scripted live smoke before the
product is called done. Strict schemas plus structural typing leak
silently and need round-trip contract tests. Derived requirements need
explicit operator sign-off, not inference. And the factory's own
disciplines — typed failures, bounded invariants, evidence-first design —
are what made each live defect cheap to localize and fix in minutes
rather than days. Those lessons are fed back into the factory's gap
ledger and gate design.

## Setup, run, test, lint, build

Use a current Node.js LTS. From this directory (`products/video-call-evaluation/`):

```bash
npm ci
cp .env.example .env.local   # set OPENAI_API_KEY
npm run dev                  # local development server
npm test                     # vitest run — offline, no network required
npm run lint                 # tsc --noEmit
npm run build                # next build
```

`OPENAI_API_KEY` is read only inside server route handlers
(`app/api/realtime/session/route.ts` and `app/api/evaluate/route.ts`) and is
never returned in a response body, logged, or referenced by any browser-
executed module (`src/browser/adapters.ts`, `src/realtimeController.ts`,
`app/page.tsx`). The browser only ever holds the short-lived ephemeral
credential minted by `/api/realtime/session`.

### Live provider probe (post-deploy acceptance)

The offline suite stubs the OpenAI seam by design, so after any deploy or
key change run the live probe as the acceptance step for the provider seam:

```bash
npm run probe:openai         # one real mint against the GA Realtime API
```

It reads `OPENAI_API_KEY` from the environment (or `.env` if present),
performs a single mint with the exact GA session payload the session route
sends, prints the minted model, session id, credential prefix (first 5
characters only) and expiry on success, or the HTTP status and provider
error classification on failure, and exits non-zero on failure. No offline
test command invokes it or the network.

## Architecture and in-memory-only session lifecycle

- **Browser controller** (`src/realtimeController.ts`): a DOM/WebRTC-free
  state machine, driven entirely through injected adapters
  (`ControllerAdapters`). It owns start gating, greeting-before-user-audio,
  transcript assembly (`src/transcript.ts`, by `item_id`), serialized usage
  submission (`src/usageQueue.ts`), bounded frame sampling/injection
  (`src/frameSampler.ts`), client-visible guardrails, input-loss recovery,
  and the exact End Session dependency order. `src/browser/adapters.ts`
  wires it to real `getUserMedia`/`getDisplayMedia`/`RTCPeerConnection`/
  `fetch`/canvas APIs; this wiring is intentionally excluded from the
  offline Vitest suite (it requires a real browser) but every lifecycle
  decision it delegates to the controller is covered offline.
- **Server routes** (`app/api/**/route.ts`) and the in-memory session store
  (`src/store.ts`) hold all session state in process memory only — no
  database, no disk persistence, no recording or media export. A process
  restart clears every session. Session records track lifecycle
  (`active`/`finalized`), an unguessable server-issued capability, bounded
  accepted evidence with monotonic sequencing, confirmed usage idempotency
  keys and totals, per-operation spend reservations, and evaluation
  claim/cache/failure state.
- **Capability boundary**: every session-mutating request (evidence
  ingestion, usage ingestion, evaluation, reconnect mint, Start New Session)
  must present both the session ID *and* the exact unguessable capability
  issued for that session by `POST /api/realtime/session`. A missing,
  malformed, mismatched, or cross-session capability is rejected (401)
  without mutating any retained state (`src/store.ts: capabilityMatches`).
  The capability is never logged and never appears in a route response
  other than the one that mints it.
- **Reservation-backed spend admission** (`src/store.ts:
  reserveOperation`/`releaseReservation`/`accountEvaluationUsage`): every
  billable operation (a Realtime connection mint, an evaluation attempt) is
  admitted only when accounted cost is below the `4.50` USD cutoff *and*
  accounted cost plus every outstanding reservation plus the candidate
  reservation does not exceed the `5.00` USD ceiling. A denied reservation
  means the provider is never called. Settlement releases the reservation
  exactly once on a known outcome (confirmed usage, or a known zero-cost
  failure before any provider call); unpriceable/unknown usage keeps the
  reservation and forces a permanent fail-closed cutoff instead of
  releasing it.
- **Contracts and schemas** (`src/config.ts`, `src/schemas.ts`,
  `src/contracts.ts`, `src/evidence.ts`, `src/responsesParser.ts`) centralize
  every ticket-pinned limit, strict Zod validation for every
  application-owned input, and forward-compatible parsing for the OpenAI
  Responses API (walking `output[]` → `message` → `output_text`/`refusal`
  content parts; the raw top-level `output_text` convenience field is never
  read).

## Model pins and override environment variables

| Purpose | Pinned value | Override variable | Allowed override values |
|---|---|---|---|
| Realtime (live) model | `gpt-realtime-2.1` | `REALTIME_MODEL` | `gpt-realtime-2.1` or the approved fallback `gpt-realtime-2.1-mini` |
| ASR model | `gpt-4o-mini-transcribe` | `ASR_MODEL` | `gpt-4o-mini-transcribe` |
| Evaluation model | `gpt-6.2-sol` | `EVALUATION_MODEL` | `gpt-6.2-sol` |
| Frame sampling interval | `5` seconds | `FRAME_SAMPLING_INTERVAL_SECONDS` | integer `2`–`15` |
| OpenAI API host | `api.openai.com` | `OPENAI_API_HOST` | `api.openai.com` or a regional host matching `<region>.api.openai.com` |
| Session spend cutoff | `4.50` USD | `SPEND_CUTOFF_USD` | any positive number |
| Reservation ceiling | `5.00` USD | `RESERVATION_CEILING_USD` | any positive number |

Invalid override values fail configuration load at process start (see
`src/config.ts`). No other limit is environment-overridable.

**Region-pinned API keys:** OpenAI keys with pinned data residency are
rejected by the global `api.openai.com` host with an "incorrect regional
hostname" provider error. Set `OPENAI_API_HOST` to the regional host the
error names (for example `us.api.openai.com`). The server uses it for the
credential mint and the evaluation call, and hands the browser the matching
WebRTC SDP exchange URL on the session mint; the host shape is validated at
startup so the API key never travels to an arbitrary hostname.

**Approved `gpt-realtime-2.1-mini` fallback condition:** the session route
(`app/api/realtime/session/route.ts`) retries the client-secret mint with
`gpt-realtime-2.1-mini` only when the primary mint against `gpt-realtime-2.1`
fails with a provider-side `5xx` (capacity/availability) response. The
browser never selects or is informed of this choice ahead of time; the
minted model is reported back in the session response purely for display.

## Configuration limits and hard caps

| Limit | Value |
|---|---|
| Provider context truncation retention ratio | `0.8` |
| `post_instructions` budget | `15000` characters |
| Realtime session `max_output_tokens` (configured and asserted before provider output is accepted; no per-response `response.create` override) | `1000` tokens |
| Response budget (includes the greeting) | `60` completed responses |
| Transcript-turn cap | `200` turns |
| Fresh-frame cap | `240` frames |
| Evaluation-frame cap | `48` frames |
| Evaluation transcript cap | `6000` UTF-8 bytes |
| Default session duration cap | `15` minutes |
| Evaluation output cap | `4000` tokens (`≤4K`) |
| Evaluation provider request timeout | `60` seconds (abort; typed `timeout` failure, evidence preserved) |
| Max evaluation request size | `10.8` MB |
| Camera/screen sampled image max dimensions | `640×360` (≤ the ticket's `1024×1024` bound), low-detail visual context |

Transcript evidence that would exceed the 6000 UTF-8-byte evaluation cap is
deterministically truncated on a Unicode code-point boundary
(`src/evidence.ts: boundTranscriptForEvaluation`) before any provider
invocation; no aggregate transcript text over the cap ever reaches the
evaluation-provider seam.

## AC9 — cost calculation, bounds, and fail-closed cutoff

Usage is priced per accepted dimension (`src/config.ts: rates`), pinned to
the **2026-12-03** pricing snapshot. Every accepted dimension maps to an
explicit configured price; unknown, missing, null, or otherwise unpriceable
usage is never defaulted to zero — it is treated as unpriceable and forces
a fail-closed cutoff instead (`src/store.ts: applyUsage`,
`src/realtimeController.ts: projectRealtimeUsage` /
`projectAsrUsage`).

The fail-closed spend cutoff defaults to **US $4.50**
(`config.spendCutoffUsd`) and is operator-overridable via
`SPEND_CUTOFF_USD`; the reservation ceiling below defaults to **US $5.00**
and is overridable via `RESERVATION_CEILING_USD` (operator ruling,
2026-12-06: a deployment may raise the bounds or set them high enough to
effectively disable the ceiling; unpriceable-usage fail-closed semantics
are unaffected). Once accumulated priced usage reaches or exceeds
the cutoff, or usage becomes unpriceable, or the client-side serialized
usage queue exhausts its retries without confirmation
(`src/usageQueue.ts`), the controller pauses the live session
(`paused_cutoff`) and prohibits further live activity until a new session is
started.

**Reservation admission.** On top of the running cutoff, every discrete
billable server-side operation (a Realtime connection mint -- initial Start
Session or an explicit reconnect -- and an evaluation attempt) reserves a
conservative worst-case USD amount before the provider is ever called
(`config.estimateRealtimeConnectionReservationUsd`,
`config.estimateEvaluationReservationUsd`). The operation is admitted only
when accounted cost is below the **US $4.50** cutoff *and* accounted cost
plus every outstanding reservation plus the candidate reservation does not
exceed the **US $5.00** reservation ceiling (`config.reservationCeilingUsd`).
Each reservation is keyed to one operation identity (a Realtime connection
ID or an evaluation attempt ID) and is released atomically exactly once:
on confirmed usage (settlement), or on a known zero-cost outcome (e.g. a
mint that never reached the provider). Missing/null/malformed/negative/
non-finite priced usage never releases its reservation -- it is retained as
uncertain exposure and forces the fail-closed cutoff, prohibiting all
further billable work including evaluation retries
(`src/store.ts: reserveOperation`, `releaseReservation`,
`markEvaluationUsageUnpriceable`).

## Recovery behavior: input loss, provider disconnect, and reconnect

- **Required-input loss** (camera, microphone, or screen track ends):
  `paused_input_loss`. The live session gates the microphone and stops
  sending further media/evidence; the browser offers a reacquire control
  per lost input (`getUserMedia`/`getDisplayMedia` again, replacing the
  corresponding `RTCRtpSender` track) and resumes `live` only once every
  required input is live again.
- **Provider disconnect** (the Realtime data channel closes unexpectedly):
  `paused_disconnected`. The peer connection is closed and capture of new
  media/evidence/response activity stops immediately. The Live Session
  screen offers **Reconnect** or **End Session** -- never an automatic
  reconnect. Reconnect (`src/realtimeController.ts: reconnectProvider`)
  mints a brand-new ephemeral credential for the *same* server-held
  session (`POST /api/realtime/session` with the existing
  `sessionId`/`capability`), builds a new `RTCPeerConnection` and data
  channel, and resumes the greeting-before-audio sequence. The prior
  credential is never reused; the server-held evidence/usage/capability for
  the session is untouched, so transcript continuity is preserved. A failed
  reconnect mint enters `paused_reconnect_failed`, offering the identical
  Reconnect-or-End controls.
- **Duration exhaustion**: the client-side duration-cap tick triggers an
  automatic End Session (not a pause) once `sessionDurationCapSeconds` is
  reached.
- **Spend cutoff**: `paused_cutoff`, described above; evaluation and any
  further billable work is prohibited from this point on, including retries.

## Local demo

Enable camera & microphone, share a screen, acknowledge consent, press
Start Session, wait for the single greeting, End Session, then inspect
Results. Evidence stays in server process memory only for the lifetime of
the session; nothing is recorded, replayed, or exported. Press **Start New
Session** from the Results screen to clear all server-held session state
(`DELETE /api/realtime/session`) and return to a clean Landing state in the
same running server process.

## Live validation checklist (post-deploy, operator/mario-guerra)

The offline suite stubs every provider seam by design (see `npm run
probe:openai` above for the one live provider-seam acceptance step). The
following numbered checks are **manual, post-commit, operator-run**
acceptance steps against a real deploy with a real `OPENAI_API_KEY`; they
are not run by any offline command and their outcomes are not committed.

1. **AC3 (Landing Start gating)** -- operator/mario-guerra: open the app,
   verify Start Session is disabled; grant camera+microphone, share a
   screen, and check the consent box one at a time, confirming Start stays
   disabled until all four are true and enables the instant the last one is
   satisfied. Expected observable outcome: Start Session is disabled/inert
   until camera, microphone, screen share, and consent are all live, then
   becomes clickable.
2. **AC4 (session creation, capability, ephemeral credential)** --
   operator/mario-guerra: press Start Session with the browser network
   panel open; inspect the `POST /api/realtime/session` response. Expected
   observable outcome: the response contains `sessionId`, an unguessable
   `capability` distinct from `sessionId`, an `ek_…` ephemeral credential,
   and an expiry, with no long-lived API key anywhere in the payload.
3. **AC5 (`OPENAI_API_KEY` never browser-visible)** -- operator/mario-guerra:
   with devtools open throughout a full session (Start through Results),
   search the network tab, console, and page source for the configured
   `OPENAI_API_KEY` value. Expected observable outcome: no match anywhere
   in browser-visible state.
4. **AC6 (microphone WebRTC + fresh credential per reconnect)** --
   operator/mario-guerra: speak during the session and confirm the AI
   participant responds (bidirectional voice over the Realtime WebRTC
   call); then simulate a provider disconnect (e.g. revoke network
   briefly) and use the Reconnect control. Expected observable outcome:
   voice interaction works live, and the reconnect mint response's
   `credential` differs from the original session's credential.
5. **AC9 (spend cutoff and reservation ceiling)** -- operator/mario-guerra:
   run a session long enough to approach the configured spend cutoff
   (or lower `spendCutoffUsd`/raise usage locally for the check) and
   observe the Live Session spend status indicator. Expected observable
   outcome: the session transitions to a visible `paused_cutoff` state at
   or before accounted cost reaches $4.50, no further billable Realtime or
   evaluation activity is admitted afterward, and a subsequent manual
   evaluation retry is rejected with a typed spend-cutoff failure.

**Do not commit** API keys, `.env`/`.env.local` files, live session
recordings, real participant transcripts, raw provider payload captures, or
live usage/billing logs from these checks. `.gitignore` already excludes
`.env*`; keep any manual notes from this checklist out of version control.

## Rehearsal Dark design tokens

Every color is defined exactly once as a CSS custom property in
`app/globals.css` (`:root`); Tailwind's theme
(`tailwind.config.ts`) references those properties only — no raw UI hex
value is introduced anywhere else in this product. Typography, the 8px
spacing rhythm, tabular numerals for timers/scores, border/radius rules,
`120ms` transitions, and visible focus rings/disabled states all derive
from the same token set. Decorative gradients, glass/backdrop blur, card
shadows, emoji UI chrome, `rounded-full` buttons, shimmer, and any animation
beyond the approved `120ms` transitions are not used.
