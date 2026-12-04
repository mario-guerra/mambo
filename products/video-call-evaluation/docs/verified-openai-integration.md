# Verified OpenAI integration

Retrieved 2026-12-03. Superseded/updated for MAMBO-10-02-01; see
`mambo-10-02-verified-facts.md` for the full baseline-verification record.

- Realtime model `gpt-realtime-2.1` and WebRTC connection, SDP offer/answer,
  data channel, `response.create` initial greeting, `response.cancel`, input
  audio buffer controls, and image input conversation items are documented at
  https://platform.openai.com/docs/guides/realtime-webrtc and
  https://platform.openai.com/docs/guides/realtime-conversations.
- Server-minted browser credential uses `POST /v1/realtime/client_secrets`,
  with a `session` request configuration and a short-lived top-level `value`
  returned by the API.
  https://platform.openai.com/docs/api-reference/realtime-sessions/create-client-secret.
  Implementation: [session route](../app/api/realtime/session/route.ts).
- ASR transcription uses `gpt-4o-mini-transcribe` via
  `input_audio_transcription.model` on the realtime session, documented at
  https://platform.openai.com/docs/guides/realtime-transcription. Usage for a
  completed transcription item arrives on
  `conversation.item.input_audio_transcription.completed` with a `usage`
  object; this product strictly validates that shape in
  [schemas](../src/schemas.ts) (`transcriptionCompletedUsageSchema`) and
  projects it in
  [realtimeController.ts](../src/realtimeController.ts) (`projectAsrUsage`).
- `gpt-6.2-sol` evaluation invocation uses the Responses API
  (`POST /v1/responses`) with `input_text` and `input_image` content parts,
  documented at https://platform.openai.com/docs/api-reference/responses and
  https://platform.openai.com/docs/guides/images. The documented payload
  shape is `output[]` → `message` items → `content[]` parts of type
  `output_text`/`refusal`; there is no documented raw top-level `output_text`
  convenience field on the Responses object, so this product never reads one.
  Parsing: [responsesParser.ts](../src/responsesParser.ts); boundary:
  [evaluate route](../app/api/evaluate/route.ts).
- Realtime usage arrives in `response.done.response.usage`, with
  `input_token_details`/`output_token_details` breakdowns, documented at
  https://platform.openai.com/docs/guides/realtime-conversations#usage-and-token-counts.
  This product never assumes an undocumented top-level `sequence`,
  `usage_semantics`, `session.usage.updated`, or `session.closed` event, and
  never reads usage from any event other than `response.done.response.usage`
  and the transcription-completed event. Live capture 2026-12-04: the GA API
  ships additive subset breakdowns beyond the documented shape —
  `input_token_details.cached_tokens_details` and
  `output_token_details.reasoning_tokens` on realtime usage, and
  `input_token_details` on transcription-completed usage. These are subsets
  of the priced counts, so validation tolerates (strips) provider-additive
  fields while still requiring the priced fields; absent or null priced
  counts remain unpriceable and force fail-closed cutoff. Validation:
  [schemas.ts](../src/schemas.ts) (`realtimeResponseUsageSchema`,
  `transcriptionCompletedUsageSchema`). Ledger: [store.ts](../src/store.ts).
- Price dimensions and the 2026-12-03 snapshot are encoded in
  [config.ts](../src/config.ts), based on https://openai.com/api/pricing/
  retrieved 2026-12-03. Every accepted dimension maps to an explicit price;
  unknown/missing/null/unpriceable usage is never treated as zero cost.

Visual context is bounded JPEG evidence, injected as `input_image` content on
`conversation.item.create` over the realtime data channel while live
(`detail: "low"`), and the same bounded frame set (capped at 48) is attached
to the Responses API evaluation call as `input_image` content. Browser
integration uses only the short-lived client-secret `value`, never the
server-held `OPENAI_API_KEY`.
