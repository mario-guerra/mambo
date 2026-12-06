# MAMBO-10-02-01 — verified facts

Phase 0 baseline verification and implementation record for "Implement
bounded, fail-closed video-call evaluation lifecycle". All work is confined
to `products/video-call-evaluation/`.

## 1. Baseline inventory (before any change)

The landed prototype (commit `13caf8e`, "baseline: land unverified 10-01
prototype…") was a minimal, single-file-per-concern Next.js 15 / React 19 /
TypeScript app. Every baseline source location relied upon below is cited by
`file:line` against that commit.

- **Realtime session minting and browser credential use** —
  `app/api/realtime/session/route.ts:1-4` minted a credential via
  `POST https://api.openai.com/v1/realtime/client_secrets` with
  `{session:{type:"realtime",model:config.realtimeModel}}` and read
  `provider.value ?? provider.client_secret?.value`. Model pin was
  `"gpt-realtime"` at `src/contracts.ts:5`.
- **Browser WebRTC/data-channel handling** — not implemented; `app/page.tsx`
  (baseline) only handled `getUserMedia`/`getDisplayMedia` gating and a
  client-only phase state machine (`app/page.tsx:1-12`, baseline). No
  `RTCPeerConnection`, no data channel, no SDP exchange, no greeting
  sequencing existed.
- **Session/evidence ownership and mutation** — `src/store.ts:1-7`
  (baseline) held only a per-session usage ledger (`seen`, `lastSequence`,
  `totals`, `costAvailable`); there was no evidence store, no finalization
  lifecycle, and no evaluation-claim tracking. `app/api/evaluate/route.ts:1-2`
  (baseline) accepted a client-supplied `evidence: Evidence[]` array directly
  in the evaluation request body — the client could submit arbitrary
  replacement "evidence" on every call.
- **Realtime transcript and usage event handling** — not implemented client-
  side in the baseline; `src/contracts.ts:11` (baseline) defined a flat
  `usageSchema` keyed by `eventId`/`sequence`/`cumulative`/`dimensions`, and
  `src/store.ts:6` (baseline) applied it with an ad hoc cumulative/delta
  branch, but no production code ever constructed or sent such an event
  (there was no realtime client).
- **End Session sequencing** — baseline `app/page.tsx` (`reset()` and the
  `"End Session"` button, baseline lines ~7-11) immediately moved the UI to
  `"evaluating"`/`"results"` without any teardown ordering, transcription
  settlement, usage confirmation, or evidence flush.
- **Evaluation route, provider invocation, parsing, retry, reset flow** —
  `app/api/evaluate/route.ts:1-2` (baseline) called `POST
  https://api.openai.com/v1/responses` with `model: config.evaluationModel`
  (`"gpt-4.1-mini"`, `src/contracts.ts:5` baseline) and parsed the result via
  `const provider=await response.json() as {output_text?:string}` — i.e. it
  read a **raw top-level `output_text`** field, which is not the documented
  Responses payload shape (see `docs/verified-openai-integration.md`). There
  was no evaluation-claim/idempotency tracking, no retry semantics, and no
  distinction between refusal/incomplete/truncated/error provider states.
- **Existing package scripts and installed dependencies** —
  `package.json` (baseline): scripts `dev`/`build`/`start`/`test` (`vitest
  run`)/`lint` (`tsc --noEmit`); dependencies `next@15.1.6`, `react@19.0.0`,
  `react-dom@19.0.0`, `zod@3.24.1`; devDependencies `typescript@5.7.2`,
  `vitest@2.1.8`, `@types/*`. No Tailwind/PostCSS/autoprefixer were present.
- **Current CSS/Tailwind configuration** — `app/style.css` (baseline) was a
  single hand-written stylesheet with raw hex colors (`#08111f`, `#10213a`,
  `#55d6be`, …) and no design-token layer; no `tailwind.config.ts` or
  `postcss.config.*` existed.

No conflict with a frozen external contract was discovered during baseline
inspection; the Responses API's documented `output[]`/`message`/
`output_text` shape (cited above and in
`docs/verified-openai-integration.md`) is the frozen contract this rework
aligns to, replacing the baseline's non-conforming raw `output_text` read.

## 2. Every changed file and why

| File | Reason |
|---|---|
| `src/config.ts` (new) | Centralizes every ticket-pinned limit (models, truncation ratio, output/response/transcript/frame caps, spend cutoff) with Zod-validated, ticket-authorized environment overrides only. |
| `src/schemas.ts` (new) | Strict, unknown-key-rejecting Zod schemas for every application-owned input (evidence envelope, transcript turns, frame metadata, usage submissions/responses, consumed usage projection, documented realtime/ASR usage shapes, evaluation request, report). |
| `src/responsesParser.ts` (new) | Forward-compatible (passthrough) Responses API parsing that walks `output[]` → `message` → `output_text`/`refusal` content parts; classifies refusal/non-completed/error/incomplete/`max_output_tokens`-truncated as explicit failures. Replaces the baseline's raw top-level `output_text` read. |
| `src/evidence.ts` (rewritten) | Bounded frame acceptance (fresh-frame cap, JPEG/size/dimension checks) plus new deterministic UTF-8-byte-boundary transcript truncation/bounding for the 6000-byte evaluation transcript cap. |
| `src/contracts.ts` (rewritten) | Fairness-prompt constant (verbatim), evaluation-prompt construction over the new `EvidenceEnvelope` shape, and cross-field report validation (ten unique categories, scored/insufficient-evidence consistency, citation and timestamp integrity, minimum observations/recommendations). |
| `src/store.ts` (rewritten) | In-memory session record with `active`→`finalized` evidence lifecycle (atomic transition, exact-replay acknowledgment, conflict rejection), idempotent sequence-keyed usage accounting (unknown-dimension rejection, conflicting-duplicate rejection, fail-closed-on-unpriceable), and evaluation claim/cache/retry state machine. |
| `src/transcript.ts` (new) | Assembles the realtime transcript by `item_id` (not arrival order): pending user-transcription registration/merge/resolve, assistant delta/done accumulation, `response.done` reconciliation, and the deterministic 200-turn cap. |
| `src/usageQueue.ts` (new) | Client-side serialized usage submission: one unconfirmed submission at a time, ≤2 retries with short backoff reusing the exact payload/idempotency key, fail-closed `unconfirmed` state after retry exhaustion, and a `drain()` used by End Session. |
| `src/frameSampler.ts` (new) | Bounded camera/screen JPEG sampling, `conversation.item.create`/`input_image`/`detail:"low"` injection, acknowledgment tracking via `conversation.item.added`/`done`, fresh-frame cap enforcement, and representative-frame selection for evaluation (≤48). |
| `src/realtimeController.ts` (new) | The browser session controller: start gating, server-minted-credential-only WebRTC setup, greeting-before-user-audio (microphone gated until data-channel open + sole successful `response.create` dispatch), realtime event handling, guardrails (duration/response-budget/spend-cutoff/frame-cap), the exact End Session dependency order, and input-loss/recovery via `RTCRtpSender.replaceTrack`. |
| `src/browser/adapters.ts` (new) | Real-browser implementations of the controller's adapter seams (`getUserMedia`/`getDisplayMedia`/`RTCPeerConnection`/`fetch`/canvas); never imported by the offline Vitest suite. |
| `app/api/realtime/session/route.ts` (rewritten) | Mints the ephemeral credential via `POST /v1/realtime/client_secrets` with the pinned model, voice, `input_audio_transcription`, `truncation` (retention-ratio), `max_output_tokens`, and `server_vad`; approved `gpt-realtime-2.1-mini` fallback only on a provider `5xx`; returns only browser-safe fields. |
| `app/api/realtime/evidence/route.ts` (new) | Strictly validates and finalizes server-owned evidence exactly once; atomic `active`→`finalized`; exact-replay acknowledgment without replacement; conflict (409) on non-exact post-finalization submissions; 404 on unknown sessions. |
| `app/api/realtime/usage/route.ts` (rewritten) | Validates deterministic session-ID + monotonic-sequence idempotency keys; rejects malformed/unknown-dimension/conflicting-duplicate input; replays exact duplicates; returns `cutoffReached`. |
| `app/api/evaluate/route.ts` (rewritten) | Validates the request before any provider call; retrieves only server-owned finalized evidence (the request schema has no evidence field, so none can be client-supplied); atomically claims an evaluation attempt (409 + attempt identity for concurrent callers); replays cached success; truncates the aggregate transcript to the byte cap before the provider call; parses via `responsesParser`; validates the report; accounts invocation usage exactly once per attempt. |
| `app/layout.tsx`, `app/globals.css` (new, replaces `app/style.css`) | Rehearsal Dark design tokens as CSS custom properties; Tailwind-ready global stylesheet. |
| `tailwind.config.ts`, `postcss.config.mjs` (new) | No compliant Tailwind/PostCSS setup existed in the baseline (verified above), so these were added per ticket section 3 item 6, together with the `tailwindcss`/`postcss`/`autoprefixer` devDependencies in `package.json`/`package-lock.json`. |
| `app/components/AppBar.tsx`, `Landing.tsx`, `LiveSession.tsx`, `Results.tsx` (new) | Rehearsal Dark Landing/Live/Results layouts: requirement cards, consent card, disabled-start explanation; dominant camera/screen/AI tiles, loss overlay/recovery; SVG score ring, category grid with insufficient-evidence badges, timestamped timeline, recommendations, copy/start-new actions. |
| `app/page.tsx` (rewritten) | Wires `RealtimeSessionController` + `src/browser/adapters.ts` to the three Rehearsal Dark screens via `useSyncExternalStore` on the controller's phase. |
| `package.json` / `package-lock.json` | Added `server-only` (required for `src/store.ts`'s `import "server-only"` to resolve outside Next's webpack build — see "validation commands" below) and the Tailwind toolchain. |
| `README.md` | Rewritten per ticket section 5. |
| `docs/verified-openai-integration.md` | Updated citations and model pins to match this rework. |
| `tests/*.test.ts`, `tests/testAdapters.ts` (new) | Offline Vitest tests covering T1–T21 and the additional required regressions (see below); test count below reflects the current tree after both remediation passes. |
| `.env.example` (new) | Documents the server-only `OPENAI_API_KEY` placement and the four ticket-authorized override variables (`REALTIME_MODEL`, `ASR_MODEL`, `EVALUATION_MODEL`, `FRAME_SAMPLING_INTERVAL_SECONDS`) without committing any secret value. |
| `.gitignore` | Added `tsconfig.tsbuildinfo` (generated by `tsc --noEmit`/incremental builds introduced by this rework's TypeScript config) so build artifacts are never committed. |
| `vitest.config.ts` (rewritten) | Reformatted, and added a `server-only` → `node_modules/server-only/empty.js` alias so Vitest's plain-Node environment (no `react-server` webpack condition) can import `src/store.ts` (which uses `import "server-only"`) without the package's unconditional throw; this has no effect on the real Next.js build. |
| `.salsa/deletion-declarations.toml` (repository root, not under `products/video-call-evaluation/`) | Required by this delivery's publication-declarations contract to declare the deletion of `app/style.css` (superseded by `app/globals.css`'s design-token system). See "Scope note" at the end of this document for why this one file is committed outside the product directory. |

## 3. Selected imports and call sites

- `app/api/evaluate/route.ts` imports `boundTranscriptForEvaluation` from
  `src/evidence.ts` and calls it before constructing the provider request
  body, guaranteeing the byte-bounding happens strictly before invocation.
- `app/api/evaluate/route.ts` imports `claimEvaluation`/
  `settleEvaluationSuccess`/`settleEvaluationFailure`/`accountEvaluationUsage`
  from `src/store.ts`; the claim call happens immediately after confirming
  finalized evidence exists and before any `fetch` to the provider.
- `src/realtimeController.ts`'s `endSession()` calls, in order:
  mic-disable → `response.cancel` (if in-flight) + bounded wait →
  pending-transcription bounded wait → `usageQueue.drain()` → `flushEvidence`
  → `pc.close()` → `runEvaluation()`. Each step returns early into a
  fail-closed phase on failure/timeout.

## 4. Producer → transformer → consumer paths

- Browser `conversation.item.input_audio_transcription.*` / `response.*`
  events (producer) → `RealtimeSessionController.handleRealtimeEvent`
  (transformer, delegates to `TranscriptAssembler`) → `turns()` (consumer:
  evidence flush payload built in `endSession()`).
- Browser `response.done.response.usage` / transcription-completed `usage`
  (producer) → `projectRealtimeUsage`/`projectAsrUsage` (transformer) →
  `UsageQueue.enqueue` → `POST /api/realtime/usage` (consumer) →
  `src/store.ts: applyUsage` (idempotent accounting consumer).
- Browser bounded frame/transcript evidence (producer) →
  `POST /api/realtime/evidence` (consumer) → `src/store.ts:
  finalizeEvidence` → `src/store.ts: getFinalizedEvidence` (evaluation
  evidence consumer, server-owned only).
- Evaluation claim/store (`src/store.ts: claimEvaluation`) → `POST
  /api/evaluate` route / provider invocation (consumer) → `app/page.tsx`
  `Results`/retry UI (consumer, via `RealtimeSessionController.lastReport`/
  `getFailure()`).
- Rehearsal Dark tokens (`app/globals.css` `:root`, producer) →
  `tailwind.config.ts` theme (consumer) → every component under
  `app/components/*` and `app/page.tsx` (consumers).

## 5. Evidence-flush request/acknowledgment/lifecycle-transition contract

`POST /api/realtime/evidence` body: `{ sessionId: string (uuid), evidence: {
transcript: TranscriptTurn[], frames: FrameMetadata[] } }`
(`evidenceFlushRequestSchema`, strict). Response: `{ acknowledged: true,
replay: boolean }` on success; `404` unknown session; `400` malformed/
unknown-key; `409` conflicting post-finalization replay. Lifecycle:
`active` → (first valid flush) → `finalized`, permanently; any subsequent
exact-byte-identical flush is acknowledged (`replay: true`) without
mutating stored evidence; any non-identical subsequent flush is rejected
with `409` and stored evidence is left untouched.

## 6. Validation commands and package scripts

Run from `products/video-call-evaluation/`:

```bash
npm ci
npm test        # vitest run — 10 files, 88 tests, all passing, fully offline
npm run lint    # tsc --noEmit — clean
npm run build   # next build — compiles, type-checks, and prerenders successfully
```

All four commands were executed in the implementation sandbox and passed;
`npm run build` requires `OPENAI_API_KEY` to be set in the environment (any
non-empty value) purely because the route module is evaluated during the
build's route-collection step — it is never embedded in build output.

No baseline script differed from the ticket's expected commands; `npm ci`
required adding `server-only` as a direct dependency (see package.json diff)
because Vitest/Node resolve `import "server-only"` outside of Next's
`react-server` webpack condition, where the package's `index.js` throws
unconditionally. `vitest.config.ts` aliases `server-only` to the package's
own `empty.js` (its documented server-safe no-op) for the test environment
only; this has no effect on the real Next.js build, which continues to use
Next's own webpack condition handling for that package.

## 7. Conflicts with frozen external contracts

None discovered. The one baseline non-conformance found (raw top-level
`output_text` parsing against the documented `output[]`/`message`/
`output_text` Responses payload shape) was a defect in the prototype, not a
frozen contract this product must preserve, and has been corrected.

## 8. Test-to-requirement traceability (T1–T21 and named regressions)

| ID | Test file | Covers |
|---|---|---|
| T1 | `realtimeController.test.ts` | Session start gating |
| T2 | `realtimeController.test.ts` | Input disconnect pauses / reconnect resumes |
| T3 | `realtimeController.test.ts` | Duration cap |
| T4 | `responsesParser.test.ts` | `output[]`/message/content walk, refusal, incomplete, unrelated fields |
| T5 | `realtimeController.test.ts` | `response.done` usage + transcription-completed usage |
| T6 | `endSession.test.ts` | End Session ordering, settlement, confirmation, acknowledgment, teardown |
| T7 | `store.test.ts`, `endSession.test.ts` | Retry uses preserved evidence |
| T8 | `store.test.ts`, `endSession.test.ts` | Failed retry clears finishing guard |
| T9 | `store.test.ts`, `routes.test.ts` | Concurrent duplicate evaluation → one provider call |
| T10 | `store.test.ts` | Successful evaluation replay avoids re-invocation |
| T11 | `realtimeController.test.ts` | Ended-track reacquisition and resume |
| T12 | `schemas.test.ts`, `store.test.ts`, `routes.test.ts` | Unknown usage dimension rejection |
| T13 | `store.test.ts`, `realtimeController.test.ts` | Unpriceable usage forces cutoff |
| T14 | `store.test.ts` | Same-key retry/deduplication accounts once |
| T15 | `realtimeController.test.ts` | Usage-submission retry exhaustion → cutoff |
| T16 | `store.test.ts`, `endSession.test.ts` | Reset and second sequential session |
| T17 | `realtimeController.test.ts` | Frame sampling / JPEG limits |
| T18 | `realtimeController.test.ts` | Frame-injection payload/ack flow |
| T19 | `realtimeController.test.ts` | Frame cap halts injection |
| T20 | `realtimeController.test.ts` | 60-response budget (incl. greeting) |
| T21 | `realtimeController.test.ts` | Spend cutoff pauses live session |

Additional named regressions: microphone gating + sole greeting dispatch
(`realtimeController.test.ts`); strict unknown-key evidence/usage rejection
(`schemas.test.ts`, `routes.test.ts`); report rejection under three
observations/recommendations (`schemas.test.ts`, `contracts.test.ts`);
provider fixtures with unrelated valid fields (`responsesParser.test.ts`);
exact UTF-8 boundary acceptance and deterministic multibyte truncation
(`evidence.test.ts`); evidence flush atomicity/exact-replay/conflict
(`store.test.ts`, `routes.test.ts`); evaluation using server-owned evidence
only (`routes.test.ts`); terminal response before pending-transcription
completion (`realtimeController.test.ts`); terminal transcription failure
without fabricated transcript/usage (`realtimeController.test.ts`);
transcription-settlement timeout blocking flush/teardown/evaluation
(`endSession.test.ts`); no `OPENAI_API_KEY` exposure (`security.test.ts`,
`routes.test.ts`); no raw top-level `output_text` parsing
(`responsesParser.test.ts`, `security.test.ts`); absence of prohibited
realtime assumptions (`realtimeController.test.ts`).

## Remediation pass (fix-stage, second review cycle)

The first review stage returned HOLD against commit `2d71a93` with nine
blocking findings. Each is root-caused below, swept for sibling instances in
the same defect class, and fixed in this remediation commit together with
regression-test-first coverage (new/extended Vitest cases that fail against
the pre-fix tree and pass after the fix; verified by applying/reverting the
fix diff against the test diff during this pass).

- **F1 (`src/realtimeController.ts:129,355-358,454-461`)** — End Session
  never tracked, cancelled, or awaited an active response. Root cause:
  `inFlightResponseId` was only ever cleared in `handleResponseDone`; no
  handler ever set it, so `endSession`'s cancel/await branch was dead code.
  Defect class: a lifecycle field written only on one side of its
  state machine. Sweep: no other "write-only" controller fields found.
  Fix: added a `response.created` event handler that records
  `response.response.id` as the in-flight id; `response.done` continues to
  clear it. Tests: `tests/endSession.test.ts` "F1 — End Session tracks,
  cancels, and awaits an in-flight response" (two cases: cancel-then-settle,
  and timeout-without-settlement fail-closed).
- **F2 (`src/realtimeController.ts:117-119,175-192`)** — Recovery replaced
  only the microphone sender's track; the camera and screen `RTCRtpSender`s
  were never tracked or replaced, so reacquisition resumed with ended
  video tracks still attached to the peer connection. Root cause: the
  ticket requirement ("replace existing sender tracks through
  `RTCRtpSender.replaceTrack`") was implemented for only one of the three
  required senders. Defect class: an instruction applied to one instance of
  a repeated pattern (mic) but not its siblings (camera, screen). Sweep:
  confirmed no other sender/track pairing was missing replacement. Fix:
  added `cameraSender`/`screenSender` fields populated in `startSession`,
  and `reacquireInput` now calls `replaceTrack` on the camera and screen
  senders in addition to the microphone. Tests:
  `tests/realtimeController.test.ts` "F2 — replaces the ended camera/screen
  sender track on reacquisition".
- **F3 (`src/realtimeController.ts:282-293`, `app/page.tsx:34-43`)** —
  Duration cap and the configured frame interval were enforced only inside
  controller methods the production UI never consulted correctly: `page.tsx`
  ignored `tickClock`'s boolean return and sampled frames every second
  regardless of `frameIntervalSeconds`. Root cause: the controller exposed
  the right primitives but the only production caller (`page.tsx`) didn't
  wire them. Fix: `page.tsx` now ends the session when `tickClock` signals
  the cap, exposes `controller.frameIntervalSeconds` (set from the minted,
  range-normalized interval), and only samples frames once that many
  seconds have elapsed. Tests: `tests/productionWiring.test.ts` (static
  source assertions — see note below on test-harness scope).
- **F4 (`src/schemas.ts:29-40`, `src/evidence.ts:9-27`,
  `app/api/realtime/evidence/route.ts:31-47`)** — `acceptFrame` (JPEG-prefix
  and encoded-byte-budget validation) existed and was unit-tested in
  isolation but was never invoked from the evidence route; the route
  finalized whatever passed the structural Zod schema alone. Root cause: a
  validation helper was written but never wired into its only production
  call site. Fix: the evidence route now runs every frame through
  `acceptFrame` (tracking per-source counts and cumulative bytes) before
  finalizing, rejecting non-JPEG or over-budget frames with 400. Tests:
  `tests/routes.test.ts` "F4 — rejects a frame with a non-JPEG payload" /
  "...exceeds the encoded-byte budget".
- **F5 (`src/realtimeController.ts:313-317,374-423`,
  `app/api/evaluate/route.ts:94-119`)** — The evaluate route only accounted
  provider usage on the success path (`if (usage) accountEvaluationUsage`),
  and defaulted missing `input_tokens`/`output_tokens` to `0` via `?? 0`,
  directly violating "do not default unknown, absent, null, or unpriceable
  usage to zero." A failed invocation (refusal, error, bad JSON, invalid
  report) left its incurred provider cost entirely unaccounted. Defect
  class: the same "fail-closed on missing usage" rule implemented correctly
  for the realtime client path (`forceCutoff`) but not for the evaluation
  provider path. Fix: added `store.markEvaluationUsageUnpriceable`; the
  evaluate route now accounts (or marks unpriceable, permanently disabling
  `costAvailable`) usage from every authorized invocation before branching
  on success/failure. Tests: `tests/routes.test.ts` "F5 — accounts usage for
  a failed evaluation invocation" / "...fails closed ... no usage".
- **F6 (`src/responsesParser.ts:42-55,84-95`,
  `app/api/evaluate/route.ts:84-95`)** — `if (data.status && data.status !==
  "completed")` treated an *absent* status as implicit success, and the
  route never checked `response.ok`, so a non-2xx HTTP failure with a
  superficially well-formed body could still be parsed as a completed
  response. Fix: the parser now requires `data.status === "completed"`
  explicitly (absent status is `not_completed`), and the route checks
  `response.ok` before parsing, settling `provider_error` on any non-2xx
  status. Tests: `tests/routes.test.ts` "F6 — treats a non-2xx HTTP response
  as an explicit provider failure".
- **F7 (`src/realtimeController.ts:308-321`)** — The delta handler called
  `mergeUserDelta` before `registerUserTranscription`, so the first delta
  for a brand-new `item_id` was silently dropped (merge is a no-op for an
  unregistered item); the completed handler never registered an item
  either, so a completion arriving with no prior delta was also dropped.
  Root cause: the ticket's "register pending user-transcription items when
  outstanding completion is established" was read as "on delta" only, not
  "on first event of either kind." Fix: both the delta and completed
  handlers now register the item before mutating it. Tests:
  `tests/realtimeController.test.ts` "F7 — registers an item before applying
  its first delta" / "F7 — resolves a completion-only item".
- **F8 (`app/page.tsx:114-115`, `app/components/LiveSession.tsx:18-42`)** —
  The camera/screen `<video>` elements were rendered with `className="hidden"`
  and never had `srcObject` assigned; `LiveSession` rendered placeholder
  `<span>Camera</span>`/`<span>Screen</span>` text instead of the actual
  feeds. This also meant `captureJpeg` could never read real frames in
  production (`videoWidth` would always be `0`). Fix: `getCameraStream`/
  `getScreenStream` added to the controller; `page.tsx` binds the live
  `MediaStream` to the video refs via `srcObject` whenever acquired or
  reacquired; `LiveSession` now renders the camera/screen tiles as real
  `<video>` elements bound to those refs instead of hidden/placeholder
  markup. Tests: `tests/productionWiring.test.ts`.
- **F9** — the above fixes each ship with a test that was verified (by
  reverting only the source fix, keeping the test) to fail against the
  pre-fix tree and pass after the fix, closing the "tests don't exercise
  the missing behavior" gap directly.

**Test-harness scope note (F3, F8):** this product has no DOM/component
rendering harness (no `jsdom`, no `@testing-library/*`) in its baseline or
current dependency set, and the ticket authorizes adding dependencies only
for the documented Tailwind/PostCSS/autoprefixer case — not a UI test
renderer. `tests/productionWiring.test.ts` therefore applies the same
static-source-assertion strategy the baseline already uses in
`tests/security.test.ts` to regression-guard the F3/F8 production-wiring
fixes without introducing an out-of-scope dependency.

Validation commands (run from `products/video-call-evaluation/`, unchanged
from the baseline record above): `npm ci`, `npm test`, `npm run lint`,
`npm run build`. All four passed for this remediation commit: 88 baseline
tests plus 16 new/extended regression tests, 104 total (11 test files),
`tsc --noEmit` clean, and `next build` compiled successfully.

## Second remediation pass (fix-stage, third review cycle)

The second review stage returned HOLD against the squashed-then-restacked
tree with six blocking findings (F1–F6 below, same labels as the findings
input to this pass; they are unrelated to the F1–F9 labels in the section
above, which belonged to the *first* remediation pass). Each is root-caused,
swept for sibling instances, and fixed here together with regression-test-
first coverage.

- **F1 — delivery shape (two commits; `.salsa/deletion-declarations.toml`
  outside `products/video-call-evaluation/`).** Root cause: the prior
  remediation pass committed its fix as a second commit stacked on the
  original delivery commit instead of amending/squashing to the one commit
  the ticket's "Dependencies" section requires, and did not account for the
  stage's own publication-declarations contract (which requires
  `.salsa/deletion-declarations.toml` — a repository-root path, not a
  product path — to declare the `app/style.css` deletion before publication
  can proceed at all). Defect class: a delivery-process/scope-boundary gap,
  not a source defect. Sweep: no other multi-commit or stray-file instances
  found; `git diff <base>..HEAD --stat` for this pass shows exactly one
  non-product path (`.salsa/deletion-declarations.toml`), which is required
  stage plumbing, not an opportunistic out-of-scope change. **Escalation
  (ticket section 2.4): the ticket's "all changes confined to
  products/video-call-evaluation/" acceptance criterion and the stage's
  fail-closed publication-declarations gate are in tension for this one
  path.** The gate is a frozen, external-to-the-ticket contract enforced by
  the factory stage itself (see the "Publication declarations contract" in
  this pass's stage instructions) and cannot be satisfied from within
  `products/video-call-evaluation/`; refusing to commit it would make
  publication impossible regardless of source-code correctness, which is a
  worse outcome than the one documented, justified, narrowly-scoped
  exception recorded here. No other path outside the product directory is
  touched. Fix: squashed the prior two-commit delivery into this single
  commit, and committed exactly the one declared deletion-declarations
  entry the stage contract requires (nothing else outside the product
  directory).
- **F2 (`src/realtimeController.ts` usage collection; `app/api/evaluate/
  route.ts:101-109`).** Root cause: `handleResponseDone`/the ASR-completed
  handler only attempted usage projection `if (usage)` was truthy, so an
  entirely **absent** `usage` field (as opposed to a present-but-null/
  malformed one) silently skipped accounting instead of forcing cutoff; and
  both projections manually cast fields (`as Record<string, unknown>`)
  instead of running the already-defined strict
  `realtimeResponseUsageSchema`/`transcriptionCompletedUsageSchema`, so a
  structurally malformed usage object could still pass through. The
  evaluate route's provider-usage check used `typeof usage.input_tokens ===
  "number"` directly on an untyped cast rather than a schema. Defect class:
  "absent" was not treated as a case of "unpriceable" alongside
  null/unknown, in both the realtime-collection and evaluation-provider
  seams described by the same ticket rule ("do not default unknown, absent,
  null, or unpriceable usage to zero"). Sweep: both `collectResponseUsage`/
  `collectAsrUsage` call sites and the one `/api/evaluate` provider-usage
  check were the only three usage-projection seams; all three are fixed.
  Fix: `projectRealtimeUsage`/`projectAsrUsage` now call
  `usage` through `realtimeResponseUsageSchema.safeParse`/
  `transcriptionCompletedUsageSchema.safeParse` unconditionally (an absent
  `usage` fails to parse `undefined` against the schema, yielding `null`,
  which forces `forceCutoff()`); the evaluate route now validates the
  provider's `usage` object through the new `responsesProviderUsageSchema`
  (passthrough, per the ticket's "permit unrelated provider fields" rule)
  before reading `input_tokens`/`output_tokens`. Tests:
  `tests/realtimeController.test.ts` "F2 — forces fail-closed cutoff when
  response.done.response.usage is entirely absent" / "...ASR usage is
  entirely absent"; `tests/realtimeController.test.ts` T20 and the new F3
  pause tests were updated to supply valid usage fixtures so budget/frame-
  cap/input-loss pause behavior stays isolated from this now-stricter
  usage-absence rule.
- **F3 (`src/realtimeController.ts` pause transitions at the former
  lines 171-175, 397-401, 320-324, 468-481).** Root cause: every pause
  trigger (input loss, response budget, frame cap, spend cutoff, unconfirmed
  accounting) only reassigned `this.phase`; none of them touched the
  microphone sender or cancelled an in-flight response, so a "paused" UI
  state did not actually stop live audio/response activity reaching the
  provider. Defect class: a cross-cutting guardrail requirement ("no
  continuation of live activity" / "never dispatch ... from recovery") was
  implemented once for End Session but never factored out for the other
  five pause call sites, each of which independently reimplemented (and
  omitted) the same requirement. Sweep: grepped every
  `this.phase = "paused_*"`/`"paused_cutoff"` assignment in the controller;
  found and fixed all five (input loss, frame cap, response budget, two
  cutoff call sites in `forceCutoff`/`checkCutoff`). Fix: added a single
  `pauseLiveActivity(nextPhase)` helper (gates the mic sender, sends
  `response.cancel` if a response is currently in flight, then transitions
  phase) and routed every pause trigger through it. Tests:
  `tests/realtimeController.test.ts` "F3 — pause states gate the
  microphone, not just the reported phase" (four cases: input-loss,
  frame-cap, response-budget, and cutoff-with-in-flight-response-cancel).
- **F4 (`app/api/realtime/session/route.ts:52-54`).** Root cause: the
  credential-extraction line accepted an undocumented nested
  `client_secret.value` fallback shape in addition to the documented
  top-level `value` (`docs/verified-openai-integration.md:11-12`), silently
  widening the trusted credential surface beyond the one contract this
  route is specified to use. Defect class: an unauthorized fallback/alias
  accepted alongside the single documented shape. Sweep: this is the only
  provider-credential extraction site in the product; no sibling instances.
  Fix: the route now reads and validates only a nonempty top-level `value`
  string; a response lacking it throws and the route returns `502` exactly
  as it already did for any other malformed-credential case. Tests:
  `tests/routes.test.ts` "F4 — rejects an undocumented nested
  client_secret.value credential shape (502), never falling back to it".
- **F5 (`src/evidence.ts:10-23`).** Root cause: `acceptFrame` only checked
  a `/9j/` string-prefix and an *estimated* byte length
  (`Math.floor((jpegBase64.length * 3) / 4)`), never actually base64-
  decoding the payload or verifying the decoded bytes were a well-formed
  JPEG (SOI `FF D8` / EOI `FF D9`), so an arbitrary string merely starting
  with `/9j/` (or any string of the right estimated length) could be
  finalized as server-owned "JPEG" evidence. Defect class: a format
  contract (ticket item "Recompress accepted samples to JPEG") checked by
  string convention instead of by decoding and verifying the actual bytes.
  Sweep: `acceptFrame` is the only frame-acceptance gate in the product
  (used by `app/api/realtime/evidence/route.ts`); no sibling check sites.
  Fix: added `decodeStrictBase64` (rejects non-alphabet characters,
  non-multiple-of-4 length, and any input that doesn't round-trip through
  `Buffer.toString("base64")`, since Node's base64 decoder is otherwise
  lenient) and `isWellFormedJpeg` (verifies decoded SOI/EOI markers);
  `acceptFrame` now uses the real decoded byte length for every budget/cap
  check instead of the prior estimate. The existing weak test (which
  asserted acceptance for a `/9j/` + filler-character string with no real
  decoded JPEG structure) was rewritten to build a fake JPEG buffer with
  real SOI/EOI markers of a controlled decoded byte length, per "never
  satisfy a finding by weakening its test" — the prior test's green result
  was itself evidence of the F5 defect, since it never actually decoded the
  payload. Tests: `tests/evidence.test.ts` "F5 — rejects a payload with the
  historical /9j/ prefix string but no real decoded JPEG SOI/EOI markers" /
  "...malformed base64..." / "...missing the JPEG EOI marker"; `tests/
  routes.test.ts`'s oversized-frame fixture was switched to a real
  SOI/EOI-bearing buffer of the same oversized decoded length so it
  continues to exercise the byte-budget rejection path specifically (not
  incidentally the format check).
- **F6 (this document).** Root cause: the prior remediation pass's record
  omitted three changed files (`.env.example`, `.gitignore`,
  `vitest.config.ts`) from the changed-file table and reported a stale test
  count (88 baseline + 16 = 104) that did not match the final tree at the
  time it was committed. Defect class: documentation drift between the
  stated validation facts and the actual committed tree. Fix: the
  changed-file table above now lists every changed path including the three
  previously-omitted files and `.salsa/deletion-declarations.toml`; the
  validation-commands section immediately below is updated to the current,
  freshly-run totals.

Validation commands (run from `products/video-call-evaluation/`), re-run for
this pass:

```bash
npm ci
npm test        # vitest run — 11 files, 114 tests, all passing, fully offline
npm run lint    # tsc --noEmit — clean
npm run build   # next build — compiles, type-checks, and prerenders successfully
```

All four passed for this remediation commit (confirmed in this pass's
sandbox immediately before committing): 11 test files, 114 tests total,
`tsc --noEmit` clean, and `next build` compiled successfully (requires
`OPENAI_API_KEY` set to any non-empty value purely because the route module
is evaluated during the build's route-collection step; the key is never
embedded in build output — see `tests/security.test.ts`).

## Scope note: `.salsa/deletion-declarations.toml`

This single file, at repository root, is the one path in this delivery that
is not under `products/video-call-evaluation/`. It is committed solely
because the factory fix-stage's publication-declarations contract refuses
publication — before any test even runs — unless the committed tree
contains this exact file declaring the `app/style.css` deletion. It
declares nothing else, grants no additional scope, and is not itself a
product-behavior change; see the F1 entry above for the full reasoning.

## Addendum (MAMBO-10-01-01): facts superseded by the capability/reservation implementation

The following facts recorded above describe the pre-MAMBO-10-01-01
implementation and are superseded; see
`docs/verified-facts.md` for the authoritative current record:

- **Evidence flush is no longer a single-shot "finalize".**
  `src/store.ts: finalizeEvidence` was replaced by `submitEvidence(sessionId,
  sequence, envelope, final)`, which enforces a monotonically increasing,
  per-session evidence sequence and accepts an authoritative cumulative
  snapshot on every accepted submission (periodic mid-session submissions
  with `final: false`, and one finalizing submission with `final: true` at
  End Session). `getFinalizedEvidence` is unchanged in meaning.
- **Every session-mutating route now requires a capability.** Sessions are
  no longer identified by `sessionId` alone; `createSession()` now returns
  `{sessionId, capability}`, and `/api/realtime/evidence`,
  `/api/realtime/usage`, and `/api/evaluate` all reject a request whose
  `capability` does not match the session's issued capability (401),
  before any mutation.
- **The Realtime per-response output-token cap is now `1000`, not `500`.**
  `config.perResponseOutputTokenCap` was repinned per the MAMBO-10-01-01
  ticket's explicit `max_output_tokens: 1000` requirement; the GA mint
  payload and the client-side assertion both reflect the new value.
- **Spend accounting is now reservation-backed, not cutoff-only.**
  `src/store.ts` adds `reserveOperation`/`releaseReservation` admission on
  top of the existing `4.50` USD cutoff, bounding accounted cost plus
  outstanding reservations plus the candidate reservation to a new `5.00`
  USD ceiling (`config.reservationCeilingUsd`). The existing cutoff-field
  semantics (`spendCutoffUsd`, unpriceable-usage fail-closed behavior) are
  retained unchanged.

## MAMBO-10-01-01 remediation addendum (second HOLD fix pass)

Three facts recorded above for the usage-ingestion route/store are updated
by this remediation pass (see `docs/verified-facts.md` for the full
root-cause/sweep record):

- **Usage submissions now carry `operationId`/`source`.** Every usage
  submission to `/api/realtime/usage` identifies the Realtime connection
  reservation it belongs to (`operationId`) and its origin (`source:
  "realtime_response" | "transcription"`). `src/store.ts: applyUsage` uses
  `operationId` to settle (release) the matching connection reservation
  exactly once confirmed, priceable usage is accounted against it.
- **Malformed/missing/negative/non-finite/empty priced usage now drives the
  authenticated session fail-closed**, not merely a 400 response: the route
  authenticates (session/capability) against a loose envelope schema
  *before* strictly validating `dimensions`, so a rejected payload is still
  attributed to a known session via `markUsageUnpriceable`.
- **Evidence ingestion now enforces two additional authoritative bounds at
  ingestion** (previously only enforced at evaluation time): the 6000
  UTF-8 byte aggregate transcript cap (`oversized`), and append-only
  extension of previously accepted evidence (`conflict` on any rewrite/
  drop), per `src/store.ts: submitEvidence`/`isExtensionOf`.
