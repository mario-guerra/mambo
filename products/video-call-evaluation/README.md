# Rehearsal — AI video-call evaluation

A bounded, server-validated, fail-closed Realtime video-call rehearsal
product. A participant practices a live, camera + screen-share + microphone
session with an AI partner; the server mints short-lived Realtime
credentials, the browser runs WebRTC directly against OpenAI, and bounded
evidence (transcript + a capped set of JPEG frames) is finalized server-side
and evaluated exactly once per attempt.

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
  (`active`/`finalized`), server-owned bounded evidence, confirmed usage
  idempotency keys and totals, and evaluation claim/cache/failure state.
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

Invalid override values fail configuration load at process start (see
`src/config.ts`). No other limit is environment-overridable.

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
| Per-response output cap | `500` tokens |
| Response budget (includes the greeting) | `60` completed responses |
| Transcript-turn cap | `200` turns |
| Fresh-frame cap | `240` frames |
| Evaluation-frame cap | `48` frames |
| Evaluation transcript cap | `6000` UTF-8 bytes |
| Default session duration cap | `15` minutes |
| Evaluation output cap | `4000` tokens (`≤4K`) |
| Max evaluation request size | `10.8` MB |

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

The fail-closed spend cutoff is **US $4.50**
(`config.spendCutoffUsd`). Once accumulated priced usage reaches or exceeds
the cutoff, or usage becomes unpriceable, or the client-side serialized
usage queue exhausts its retries without confirmation
(`src/usageQueue.ts`), the controller pauses the live session
(`paused_cutoff`) and prohibits further live activity until a new session is
started.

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

## Local demo

Enable camera & microphone, share a screen, acknowledge consent, press
Start Session, wait for the single greeting, End Session, then inspect
Results. Evidence stays in server process memory only for the lifetime of
the session; nothing is recorded, replayed, or exported.
