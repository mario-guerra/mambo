# Verified facts — MAMBO-69249-03-02 production media acquisition and trusted-interaction boundary

**Ticket:** MAMBO-69249-03-02 ("Implement Production Media Acquisition
and Trusted-Interaction Boundary"), second sequential member of the
decomposed member ticket `MAMBO-69249-03`
(`docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-03.md`),
epic `MAMBO-E-02-rehearsal-v3`, program
`01a272c9-1aaa-7d78-a58d-8a4c3962b161`. Blocks MAMBO-69249-03-03/-04/-05;
blocked by MAMBO-69249-03-01 (merged — see
`docs/mambo-69249-03-verified-facts.md`).

**Remediation addendum (2026-12-15, fix-stage pass):** the original
take under this ticket added a separate `/dev-harness/capture-setup`
route for the reason §3 below documents, and the review stage HOLD
found that both Playwright cases therefore never exercised "the actual
production setup route" the ticket's Live Seams section requires.
Remediated by deleting that route and moving the identical
repository-controlled-response substitution directly into the real
production route, `app/page.tsx`, behind
`playwrightOnlyPermittedOverride()` — gated by the exact same
non-request-derived `REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS` server
variable, read only by `app/page.tsx` itself now instead of a dedicated
page. `tests/browser/captureControl.spec.ts` and
`playwright.config.ts`'s `webServer.url` now target `/` directly. §3,
§6, and §7 below describe the original (superseded) route; see
`app/page.tsx`'s own docstring for the current mechanism. This
remediation pass also added `revokeSource` (a second concurrent
terminal transition, `"blocked"`, distinct from `stopSource`'s
`"ended"`) to `src/media/mediaCaptureController.ts`, wired `CaptureSetup`
to call it when a mounted `capturePermitted: true` decision is revoked,
and added real unmount teardown to `useMediaCaptureController.ts` — see
that hook's and `CaptureSetup.tsx`'s own docstrings for the full
rationale (finding `media-lifecycle-revocation`).

**Second remediation addendum (2026-12-15, fix-stage pass #2):** this
pass addressed two further review findings against the state described
above.

- `unverified-error-name-classification`:
  `src/media/acquisitionErrorClassification.ts`'s classifier accepted
  any object carrying a recognized string `name` (duck typing), so a
  spoofed/non-`DOMException` unknown failure could be misclassified as
  `denied`/`unavailable`/`abort` instead of failing closed as
  `"unknown"` (→ `blocked`). Fixed by requiring a genuine `DOMException`
  instance (`error instanceof DOMException`) before trusting `.name` —
  see that module's own `verifiedDomExceptionName()` docstring. Swept
  and fixed the one sibling instance this defect class had:
  `tests/media/mediaCaptureController.test.ts` rejected its deferred
  promises with the same duck-typed `{ name }` stand-ins; updated to
  reject with real `DOMException` instances so those tests still
  exercise the (now-correct) real classification behavior rather than
  silently starting to assert `"unknown"`/`"blocked"` for what the test
  names claim is `"denied"`/`"unavailable"`/`"abort"`.
  `tests/media/acquisitionErrorClassification.test.ts` also gained a new
  `describe` block asserting a plain object or non-`DOMException` `Error`
  subclass carrying a recognized name now classifies as `"unknown"`, not
  the name it spoofs.
- `production-readiness-test-bypass`: `app/page.tsx`'s
  `playwrightOnlyPermittedOverride()` previously activated on
  `process.env.REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS === "1"`, a fixed,
  human-guessable value — a deployable "leftover debug backdoor"
  (CWE-489/CWE-798): any production instance with that exact environment
  variable set to `"1"` for any reason (leaked CI config, copy-pasted
  env file, typo) would render every participant `capturePermitted:
  true`. Two alternatives were investigated and rejected before landing
  the fix below: (1) gating on `process.env.NODE_ENV !== "production"`
  and switching the Playwright `webServer` to `next dev` — reproduced,
  by direct experiment, that a genuine Playwright `page.click()` never
  reaches React's `onClick` handler under `next dev`, under *both*
  `--turbopack` and `--webpack`, which would have silently broken the
  "genuine trusted click reaches the adapter" proof this suite exists to
  make (see §4 below, unchanged); (2) build-time-inlining the variable
  via `next.config.ts`'s `env` map — confirmed, by inspecting the
  compiled `.next/server` output directly, that Next.js does not inline
  `env`-listed variables into server-component/Node-runtime code (only
  into code that would otherwise lack `process.env` access), so the
  dynamic runtime read — and the bypass risk — remained unchanged. The
  fix actually applied: `playwright.config.ts` now generates a fresh
  256-bit random hex token (`crypto.randomBytes(32).toString("hex")`)
  every `test:browser` invocation, never written to any committed file,
  and `app/page.tsx`'s `isPlaywrightHarnessToken()` requires the
  environment variable's value to match `/^[0-9a-f]{64}$/` exactly —
  rejecting the old `"1"` value and any other short/guessable value —
  before ever substituting the fixture decision. Verified: `next start`
  with `REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS=1` now renders the
  blocked notice (`capture-setup-blocked`), not the capture controls;
  the same server with a freshly generated 64-hex-character token
  renders `capture-source-controls`. `npm run test:browser` still passes
  both cases end to end against the real production build.

**Date of verification:** 2026-12-15. All repository inspection and
command execution recorded below was performed on this date, from the
repository checkout at this commit's parent, following the same
no-inference, `file:line`-cited discipline every prior member of this
product established.

## 1. New production modules

- `src/media/types.ts` — `MediaSourceKind` ("microphone" | "camera" |
  "screen", line 16), `MEDIA_SOURCE_KINDS` (line 19), the full
  `SourceState` domain (`not_requested`/`requesting`/`active`/`denied`/
  `ended`/`unavailable`/`blocked`, line 41), `MediaStreamTrackLike`/
  `MediaStreamLike` structural interfaces (lines 60-73) a real
  `MediaStreamTrack`/`MediaStream` satisfies directly and a deterministic
  test can substitute a plain object for.
- `src/media/browserMediaAdapter.ts` — `MediaApiUnavailableError` (line
  12), the `MediaAdapter` interface (line 32), and
  `createBrowserMediaAdapter()` (line 80), the sole production
  implementation: `requestMicrophone` calls
  `getUserMedia({audio:true,video:false})`; `requestCamera` calls
  `getUserMedia({audio:false,video:true})`; `requestScreen` calls
  `getDisplayMedia({video:true})`; `stopStream` calls `track.stop()` for
  every track and is safe to call repeatedly or with `undefined`.
  Throws `MediaApiUnavailableError` (never lets an unrelated `TypeError`
  escape) when `navigator`/`navigator.mediaDevices`/the specific method
  is absent.
- `src/media/acquisitionErrorClassification.ts` —
  `classifyAcquisitionError` (line 77), mapping verified `DOMException`
  names (cited to MDN in the module's own docstrings, lines 17-61,
  each naming the exact MDN "Exceptions" anchor the classification
  rests on) to exactly one of `denied` / `unavailable` / `abort` /
  `unknown`: `NotAllowedError`/`SecurityError` (line 31) → `denied`;
  `NotFoundError`/`NotReadableError`/`OverconstrainedError` (line 48) →
  `unavailable` (same as `MediaApiUnavailableError`); `AbortError`
  (line 59) → `abort`; anything else (including a non-`DOMException`-
  shaped thrown value) → `unknown`.
- `src/media/mediaCaptureController.ts` — `createMediaCaptureController`
  (line 68), the guarded state machine. `requestSource` (line 110)
  requires `context.selected === true` and
  `context.capturePermitted === true` before ever calling the adapter,
  and does nothing if the source is already `"requesting"` or
  `"active"`. Each source carries a monotonically increasing token
  (line 71); `stopSource` (line 159) and any concurrent terminal
  transition increment it immediately, so a later-settling stale
  acquisition (success or failure) is dropped entirely rather than
  overwriting the concurrent transition's state — this is the exact
  mechanism implementing "acquisition abort restores `not_requested`
  unless a concurrent terminal transition determines `ended` or
  `blocked`" (ticket Technical).
- `src/media/productionMediaCaptureController.ts` —
  `createProductionMediaCaptureController()` (line 17): the one
  production call site that ever constructs
  `createBrowserMediaAdapter()`. `tests/media/adapterSoleCaller.test.ts`
  statically sweeps every `.ts`/`.tsx` file under `app/` and `src/`
  (excluding this file and the adapter module itself) and asserts none
  of them contains a real ES import binding `createBrowserMediaAdapter`
  (comments/docstrings that merely name it are stripped before the
  sweep, so this is not satisfiable by prose alone).
- `app/components/useMediaCaptureController.ts` — the one hook
  `CaptureSetup.tsx` calls to obtain the controller: `useMemo` to
  construct exactly one `createProductionMediaCaptureController()` per
  mount, `useSyncExternalStore` (React's own standard external-store
  integration, not a hand-rolled subscription mechanism) to re-render on
  every state transition.

## 2. The trusted-interaction boundary

- `app/components/CaptureSetup.tsx`'s `SourceSelectionControls` builds
  one click handler per source (`handleRequestSource`, inside the
  component). The handler's **first** statement checks
  `event.nativeEvent.isTrusted !== true` and returns immediately if so
  — before `controller.requestSource` is ever called, and therefore
  before the adapter or any platform `getUserMedia`/`getDisplayMedia`
  call. `event.nativeEvent` is React's own direct reference to the
  original browser `MouseEvent` (confirmed:
  `node_modules/react-dom/cjs/react-dom-client.development.js:21872`
  declares `isTrusted: 0` in `EventInterface`, React's convention for
  "copy this property from the native event unchanged" — the synthetic
  event's own `.isTrusted` is therefore already the real value too; this
  implementation reads it via `.nativeEvent` for maximum directness).
- No function in this product converts trust to a caller-supplied
  boolean: `MediaCaptureRequestContext`
  (`src/media/mediaCaptureController.ts:15-20`) has exactly two fields,
  `selected` and `capturePermitted`, neither of which is a trust flag;
  `grep -rn "isTrusted" app src` (excluding this doc) matches exactly
  three lines, all within `app/components/CaptureSetup.tsx` (one
  docstring sentence, line 217) and
  `src/media/mediaCaptureController.ts` (one docstring sentence, line 9)
  plus the one actual runtime check
  (`app/components/CaptureSetup.tsx:227`) — confirming there is exactly
  one production call site that ever reads `isTrusted`, and no alternate
  trusted-capture entry point exists anywhere else in this product.

## 3. Why a Playwright harness route exists, and how it is scoped

`src/readiness/liveFacts.ts` (committed by MAMBO-69249-02, unmodified by
this member) hardcodes both `loadLiveProviderFacts` and
`loadRuntimeAttestation` to always return `null` in production, with its
own docstring stating "no request input, query parameter, header,
cookie, or production fixture selector may ever reach this seam." Since
`verifyReadiness` short-circuits to `capturePermitted: false` whenever
`liveFacts` is `null` (`src/readiness/verify.ts:90-96`), the real
participant route (`/`, `app/page.tsx`) can never render
`capturePermitted: true` in any deployment of this product today — which
makes it structurally impossible to prove, against that exact route,
that a genuine trusted click reaches the production capture control.

`app/dev-harness/capture-setup/page.tsx` resolves this without touching,
relaxing, or making request-reachable any part of that fail-closed
pipeline: it imports nothing from `src/readiness/verify.ts` or
`src/readiness/liveFacts.ts`, never calls `verifyReadiness`/
`readinessEnvelope`/`loadLiveProviderFacts`/`loadRuntimeAttestation`, and
instead constructs a `ReadinessStatus` fixture the same way every
already-committed test for `CaptureSetup` does
(`tests/captureSetup.test.tsx`'s `READY` fixture), passed through
`CaptureSetup`'s existing public `response` prop — the same
repository-controlled-response seam this product's own committed tests
already use. It renders the real, unmodified `CaptureSetup` component;
every subsequent interaction runs through the real, committed
`SourceSelectionControls`/`useMediaCaptureController`/
`createProductionMediaCaptureController`/`createBrowserMediaAdapter`
chain.

The route 404s (`notFound()`, `app/dev-harness/capture-setup/page.tsx`)
unless a dedicated server-process environment variable,
`REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS`, is set to exactly `"1"` — read
only via `process.env`, never from any request input, query parameter,
header, or cookie, so no participant request can ever set it. The only
place this repository ever sets it is `playwright.config.ts`'s
`webServer.env` (confirmed: `grep -rn
"REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS"` matches exactly those two
files). A real deployment that never sets this variable always 404s at
this route; every other route and every existing test in this product is
unaffected.

## 4. Why the Playwright `webServer` runs the production build, not `next dev`

Investigated and rejected during this member's implementation: running
`tests/browser/captureControl.spec.ts` against `next dev`. Direct
reproduction (a minimal client component with a single `onClick`
counter button, mounted via a throwaway dev-only route, driven by
Playwright's real `locator.click()`, `page.mouse.click()`, and keyboard
`Enter`/`Space` activation) showed the click/keyboard activation
reaching the real DOM (confirmed via a capture-phase
`document.addEventListener("click", ..., true)` probe logging
`isTrusted=true` and the correct `data-testid`) but never invoking
React's `onClick` handler, while an equivalent plain HTML
button + `addEventListener("click", ...)` on the same dev server
responded correctly. The discrepancy reproduces only under `next dev`
(Turbopack's HMR client, loaded only in development mode, running
alongside React); it does not reproduce against this product's real
production build (`next build` then `next start`), where the identical
Playwright click correctly reaches the real `onClick` handler. Rather
than build a workaround for a development-only tooling interaction this
ticket's required behavior does not depend on, `playwright.config.ts`'s
`webServer.command` runs `npm run build && npm start -- --port 4310`:
the exact two commands this ticket's Acceptance Criteria already require
to exit zero, run together, against which the browser-path check
executes. This also means the committed check exercises the same
server mode (`next start`, `NODE_ENV=production`) a real deployment
runs, which is strictly more representative than testing against the
development server would have been.

## 5. Browser/version pinning

- `@playwright/test` is pinned to the exact version (`1.65.2`, not a
  caret range) whose bundled Chromium revision (`1255`,
  `node_modules/playwright-core/browsers.json`) matches this
  environment's prebuilt, pre-cached browser binary at
  `$PLAYWRIGHT_BROWSERS_PATH` (`/usr/local/playwright-browsers`,
  `chromium-1255/`, confirmed present and executable: `node -e
  "require('playwright-core').chromium.launch()..."` succeeds and
  renders a page — §6). A caret range would risk resolving a later
  `@playwright/test` whose bundled browser revision this environment's
  pre-cached binary no longer matches, failing `npm run test:browser`
  with a missing-browser error in exactly the environment this check
  must run in.
- `package.json`'s `devDependencies` is the only place
  `@playwright/test` is declared (`dependencies` is unchanged, still
  only `next`/`react`/`react-dom`) — confirmed: `node -e
  "console.log(Object.keys(require('./package.json').dependencies))"`
  lists none of `@playwright/test`/`playwright`/`playwright-core`.

## 6. Modified/added file list

```
 M .gitignore
 M README.md
 M app/components/CaptureSetup.tsx
 M package-lock.json
 M package.json
 M vitest.config.ts
?? app/components/useMediaCaptureController.ts
?? app/dev-harness/capture-setup/page.tsx
?? playwright.config.ts
?? src/media/
?? tests/browser/captureControl.spec.ts
?? tests/captureControls.test.tsx
?? tests/media/
```

`.lockedfiles` (repository root) matches no path touched by this
member. `.gitignore` gains `test-results`/`playwright-report`/
`blob-report`/`playwright/.cache` (Playwright's own default output
directories, parallel to the existing `coverage` entry); no existing
ignore entry is changed.

`vitest.config.ts` gains one `test.exclude` entry,
`"tests/browser/**"` (appended to `configDefaults.exclude`, not in
place of it), so Vitest's own default include glob never also tries to
collect and run the Playwright spec file; no other Vitest/TypeScript
configuration is touched.

## 7. Command evidence

Commands executed from `products/video-call-evaluation-v3/` on
2026-12-15, after every change in this commit, in the exact order and
form this ticket's Acceptance Criteria require:

| Command | Result |
|---|---|
| `npm ci` | Success — 210 packages (was 206 before this member; +4 for `@playwright/test`/`playwright`/`playwright-core`/`fsevents`-class optional deps), 0 vulnerabilities. |
| `npm run build` (`next build`) | Success — route summary adds `ƒ /dev-harness/capture-setup` alongside the unchanged `ƒ /`, `ƒ /api/readiness`, `ƒ /api/sessions`, `ƒ /api/sessions/[id]/recovery`, `○ /_not-found`. |
| `npm test` (`node scripts/run-formal-model.mjs && vitest run`) | Success — formal-model runner unchanged (`invariantHolds: true`, exit 0); **26 Vitest test files, 317 tests, all passing** (was 21 files / 272 tests before this member; +5 new files / +45 new tests: `tests/media/acquisitionErrorClassification.test.ts` (11), `tests/media/browserMediaAdapter.test.ts` (9), `tests/media/mediaCaptureController.test.ts` (15), `tests/media/adapterSoleCaller.test.ts` (4), plus `tests/captureControls.test.tsx` (6)). Every pre-existing test file passes unmodified. |
| `npm run lint` (`tsc --noEmit`) | Success — no type errors across the whole product, including every new/changed file. |
| `npm run test:browser` (`playwright test`) | Success — **2 tests passing** (`tests/browser/captureControl.spec.ts`): a genuine trusted `page.click()` reaches the stubbed platform boundary beneath the real production adapter (resulting state: `Active`); an untrusted synthetic `dispatchEvent` click does not (resulting state stays `Not requested`, zero platform calls recorded). |

Verified post-build: `grep -rl "createPublicKey\|node:crypto"
.next/static` returns zero matches — the new `src/media/*` modules
import nothing from `node:crypto`, so the client bundle's existing
guarantee (no server-only readiness/session code reaches the browser)
is unaffected by this member.

Manually verified gating behavior (§3): `next start` with
`REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS` unset returns HTTP 404 for
`/dev-harness/capture-setup` and HTTP 200 for `/`; the same server with
`REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS=1` returns HTTP 200 for
`/dev-harness/capture-setup`, rendering the real `request-source-*`
controls.
