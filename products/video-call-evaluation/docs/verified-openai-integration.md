# Verified OpenAI integration

Retrieved 2026-12-03.

- Realtime model `gpt-realtime` and WebRTC connection, SDP offer/answer, data channel, `response.create` initial greeting, `response.cancel`, input audio buffer controls, and image input conversation items are documented at https://platform.openai.com/docs/guides/realtime-webrtc and https://platform.openai.com/docs/guides/realtime-conversations.
- Server-minted browser credential uses `POST /v1/realtime/client_secrets`, with `session` request configuration and short-lived `value` returned by the API. https://platform.openai.com/docs/api-reference/realtime-sessions/create-client-secret. Implementation is [session route](../app/api/realtime/session/route.ts) lines 4-5.
- `gpt-4.1-mini` accepts image input through Responses API content input. https://platform.openai.com/docs/models/gpt-4.1-mini and https://platform.openai.com/docs/guides/images. Evaluation boundary is [evaluate route](../app/api/evaluate/route.ts) lines 2-3.
- Realtime usage arrives in server events and has input/output token details. Usage counters can be cumulative, so this product accepts only ordered event identities and marks spend unavailable after unsafe regressions. https://platform.openai.com/docs/guides/realtime-conversations#usage-and-token-counts. Ledger is [store](../src/store.ts) lines 4-5.
- Price dimensions and snapshot are encoded in [contracts](../src/contracts.ts) line 5, based on https://openai.com/api/pricing/ retrieved 2026-12-03. Provider event IDs and ordered sequence are required locally before aggregation.

Visual context is bounded JPEG evidence, sent as supported image-input conversation items over the realtime data channel while live. Browser integration must use only the short-lived `value`, never the server key.
