# AI video-call evaluation

Use Node.js LTS. Copy `.env.example` to `.env.local`, set `OPENAI_API_KEY`, then run `npm install`, `npm run dev`, `npm test`, and `npm run build`.

The prototype has Landing, Live Session, and Results. Landing requires browser camera, microphone, screen sharing, and explicit consent. A stopped required track pauses the live session, freezes active time, stops sampling, and requires replacement input plus Reconnect. Start New Session disposes browser tracks and state.

Realtime uses `gpt-realtime`; image evaluation uses `gpt-4.1-mini`. Pricing snapshot is 2026-12-03. Default sampling is five seconds, duration is 900 seconds, maximum 120 JPEG frames per camera and screen stream, 640×360 dimensions, 45 KB encoded frame budget, 200 transcript turns, and a 10.8 MB evaluation request. Ten minutes retains 120 samples per stream and its documented bounded estimate remains below USD 5 under the committed pricing schedule.

Evidence stays in browser/process memory. The server validates immutable evidence IDs, request bounds, citations, report shape, and usage event attribution. Realtime dimensions are priced separately and unavailable if event ordering cannot safely establish spend. Local demo: enable media, share a screen, acknowledge consent, start, end, then inspect Results.
