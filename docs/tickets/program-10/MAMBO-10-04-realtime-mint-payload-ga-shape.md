# MAMBO-10-04 — Realtime mint uses the GA session shape; provider failures become diagnosable

**Sprint:** program 10 / W1 · **Priority:** P0 · **Effort:** S ·
**Status:** MERGED (landed manually by the operator on 2026-12-04 after
five factory takes failed to converge; convergence post-mortem pending)

**Depends on:** the landed MAMBO-10-03 tree (publication 2d91fda2,
merge `9f49e33`). Touches only `products/video-call-evaluation/`; no
file outside that directory is created, modified, or deleted.

**Spec basis:** this ticket is the sole binding authority for the
builder; every binding fact is stated in full below.

## 1. Why — a second defect escape, at the live provider seam

Operator acceptance testing (2026-12-04, valid `sk-proj-*` OpenAI
platform key in `.env`, `npm run dev`) cannot start a session: every
mint attempt returns `realtime_unavailable` and the UI sticks on
"connecting". The offline suite passes because it fakes the provider
seam by design; no gate can exercise the real OpenAI contract. The
payload the session route sends was never accepted by the GA Realtime
API, and the route's error handling destroyed every clue.

## 2. Verified facts (live reproductions, 2026-12-04)

1. The session route (`app/api/realtime/session/route.ts`) POSTs to
   `https://api.openai.com/v1/realtime/client_secrets` with
   `session.voice`, `session.input_audio_transcription`, and
   `session.turn_detection` at the top level of `session`.
2. The live API rejects that payload with HTTP 400:
   `{"error":{"type":"invalid_request_error","code":"unknown_parameter","param":"session.voice","message":"Unknown parameter: 'session.voice'."}}`.
3. The following payload was accepted live and returned a real
   ephemeral credential (top-level `value` = `ek_…`, `expires_at`, and
   an echoed `session` object with `model: "gpt-realtime-2.1"`):

   ```json
   {
     "session": {
       "type": "realtime",
       "model": "gpt-realtime-2.1",
       "audio": {
         "input": {
           "transcription": { "model": "gpt-4o-mini-transcribe" },
           "turn_detection": { "type": "server_vad" }
         },
         "output": { "voice": "verse" }
       },
       "truncation": { "type": "retention_ratio", "retention_ratio": 0.8 },
       "max_output_tokens": 500
     }
   }
   ```

   `truncation` and `max_output_tokens` are valid at the `session` top
   level; the existing response parse (top-level `value`, refusing the
   undocumented nested fallback) is correct and must not change.
4. The route's `catch` discards the provider response entirely:
   nothing is logged server-side, and every non-5xx mint failure —
   including `invalid_api_key` (401) and `unknown_parameter` (400) —
   is reported to the browser as `realtime_unavailable` with
   `retryable: true`. A misconfiguration is presented as a transient
   outage.

## 3. Required change

1. **GA payload shape.** The session route's `sessionConfig` moves
   voice, transcription, and turn detection into the GA nesting shown
   in fact 3, preserving the exact pinned values (`config.asrModel`,
   `voice: "verse"`, `server_vad`, retention ratio, per-response
   output cap) and the 5xx-only `gpt-realtime-2.1-mini` fallback
   semantics (the fallback mint uses the same GA shape).
2. **Diagnosable failures, honest taxonomy.** On a non-ok provider
   response the route logs — server-side only — the HTTP status and
   the provider `error.code`/`error.param`/`error.type` (never the
   API key, never any credential, never request or response bodies
   wholesale). Mint failures map by class: provider 4xx → HTTP 503
   with the existing non-retryable `configuration` error code
   (operator must fix key/payload/account); provider 5xx (after the
   fallback attempt) and network errors → the existing retryable
   `realtime_unavailable`. Browser-visible bodies carry no provider
   payload details beyond this classification.
3. **Operator live probe.** A server-side script exposed as
   `npm run probe:openai` performs one real mint with the GA payload
   using `OPENAI_API_KEY` from the environment, prints the minted
   model, session id, credential prefix (first 5 characters only) and
   expiry on success, or the logged status/error classification on
   failure, and exits non-zero on failure. README documents it as the
   post-deploy acceptance step for the provider seam. The probe is
   NOT wired into any offline test command.

## 4. Acceptance criteria

1. [ ] A unit test asserts the exact serialized mint request body
   (GA shape, all pinned values) for both the primary and fallback
   mint, via the injectable fetch seam; it fails against the current
   top-level shape.
2. [ ] Error-mapping tests: provider 400 and 401 responses yield the
   `configuration` non-retryable error with HTTP 503 and no fallback
   attempt; provider 5xx triggers exactly one fallback mint and, if
   that also fails, yields `realtime_unavailable` retryable; network
   rejection yields `realtime_unavailable` retryable.
3. [ ] A test asserts the server-side failure log line contains
   provider status and `error.code` and does not contain the API key
   or any `ek_`/`sk-` credential material.
4. [ ] `npm run probe:openai` exists, uses the GA payload, and the
   README documents it; no offline test invokes the network.
5. [ ] Full product suite green offline: `npm test`, `npm run lint`,
   `npm run build`.

## 5. Out of scope

- Any change to the browser controller, UI, adapters, store,
  evaluation route, model pins, caps, or pricing.
- Any change to the credential response parse.
- Retry loops, backoff, or queueing in the session route.
- Factory-side gates (the live-probe gate question is SALSA-3-44
  material).

## 6. Permitted new dependencies

None.

## 7. Validation

From `products/video-call-evaluation/`: `npm test`, `npm run lint`,
`npm run build`. Operator afterward: `npm run probe:openai` with a
real key, then a full browser session start.
