# Verified facts — MAMBO-69249-03-01 disclosure-first readiness setup

**Ticket:** MAMBO-69249-03-01 ("Verify Runtime Contracts and Deliver
Disclosure-First Readiness Setup"), first sequential member of the
decomposed member ticket `MAMBO-69249-03`
(`docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-03.md`),
epic `MAMBO-E-02-rehearsal-v3`, program
`01a272c9-1aaa-7d78-a58d-8a4c3962b161`. Blocks
MAMBO-69249-03-02/-03/-04/-05; blocked by MAMBO-69249-04 (satisfied —
MAMBO-69249-04-01 is already committed; see §3).

**Date of verification:** 2026-12-15. All repository inspection and
command execution recorded below was performed on this date, from the
repository checkout at this commit's parent, following the same
no-inference, `file:line`-cited discipline
`docs/verified-facts.md`/`docs/mambo-69249-02-verified-facts.md`/
`docs/mambo-69249-04-verified-facts.md` established for this product.

## 1. Package manifest, scripts, and deterministic command registration

- `package.json:6-10` — scripts: `"dev": "next dev"`, `"build": "next
  build"`, `"start": "next start"`, `"test": "node
  scripts/run-formal-model.mjs && vitest run"`, `"lint": "tsc --noEmit"`.
  This member adds **no new script and no new dependency**: `package.json`
  and `package-lock.json` are unchanged by this commit (confirmed by
  `git status --short package.json package-lock.json` reporting no
  changes, re-run after every change below — §8).
- `config/test-commands.v2.toml:75-101` (repository root) — the v3
  registration (`npm ci` / `npm test` / `npm run lint` / `npm run build`,
  each `cwd = "products/video-call-evaluation-v3"`) already exists and
  already runs every command this ticket's Acceptance Criteria require.
  **No change made to this file** (ticket Validation: "Preserve existing
  test registration and command behavior").
- `.lockedfiles:1-15` (repository root) — read in full. No glob matches
  any path under `products/video-call-evaluation-v3/`. No locked path is
  created, modified, or deleted by this commit.
- `tsconfig.json:9,12,20-24` — `"strict": true`, `"moduleResolution":
  "bundler"`, `"paths": { "@/*": ["./*"] }`. Every new module this member
  adds imports the same way existing modules do: relative imports within
  `src/readiness/*` (e.g. `src/readiness/runtimeContract.ts` imports
  `./types`) and the `@/`-prefixed alias from components/tests (e.g.
  `app/components/CaptureSetup.tsx` imports
  `@/src/readiness/runtimeContract`, `@/src/sessions/types`), mirroring
  `app/api/readiness/route.ts:2`'s existing `@/src/readiness` import.
- `vitest.config.ts:11,19-22` — default `test: { environment: "node" }`
  with the `@` alias wired to `resolve.alias`; the committed
  `@vitejs/plugin-react` plugin (`vitest.config.ts:15`) is what already
  makes `tests/homePageRender.test.tsx`/`tests/readinessNotice.test.tsx`
  able to render JSX under `// @vitest-environment jsdom`. This member's
  three new test files follow the identical, already-established split:
  `tests/readinessRuntimeContract.test.ts` is a plain Node-environment
  unit test (pure logic, no DOM); `tests/captureSetup.test.tsx` and
  `tests/setupRouteIntegration.test.tsx` both open with
  `// @vitest-environment jsdom`, exactly like
  `tests/readinessNotice.test.tsx`/`tests/homePageRender.test.tsx`
  already do. No vitest/tsconfig/package.json configuration is touched.

## 2. Current test setup and formal-model runner (reused, not re-implemented)

- `scripts/run-formal-model.mjs` (unchanged) runs ahead of `vitest run`
  in the `test` script (`package.json:9`) and checks the committed
  `RehearsalProviderGate` finite model
  (`src/formal/providerGateModel.mjs`) for invariant/coverage holes. This
  member adds no new formal model: the "Browser Media and Disclosure
  Controller" formal model (`spec.md`'s `RehearsalMediaController` TLA+
  module, also embedded in the design manifest `spec.md:643`) governs
  actual *media acquisition* (`getUserMedia`/`getDisplayMedia`,
  independent mic/camera/screen on/off/denied/ended states) — out of
  scope for this increment, which implements only disclosure-first
  setup gating, not acquisition (see §6, scope boundary). Formal-model
  work for that controller is left to the capture-acquisition follow-on
  members this ticket blocks (MAMBO-69249-03-02 onward).
- `tests/readinessRoute.test.ts:1-12,100-124` (`buildRequest`, plus the
  failure-boundary `describe` block's `vi.resetModules()` +
  `vi.doMock("@/src/readiness", ...)` + fresh `await
  import("@/app/api/readiness/route")` pattern) is the established
  repository-controlled-response integration-test pattern for a
  production consumer of the readiness domain. This member's
  `tests/setupRouteIntegration.test.tsx` follows the identical pattern,
  applied to the application setup route (`app/page.tsx`) instead of the
  API route: it mocks only `@/src/readiness`'s `readinessEnvelope`
  export (preserving every other real export via
  `vi.importActual`), then freshly re-imports and renders the real,
  committed `app/page.tsx` — not a copy — against a scripted
  ready/blocked/malformed/contradictory decision (ticket Live Seams:
  "Add or extend a committed integration test that mounts the actual
  setup route and exercises the production readiness client/route path
  with repository-controlled server behavior").
- `tests/readinessNotice.test.tsx`/`tests/homePageRender.test.tsx`
  (unchanged by this commit — confirmed by `git status --short`, §8) are
  the established jsdom component/page-render test convention this
  member's `tests/captureSetup.test.tsx` follows for the new
  `CaptureSetup` component.

## 3. Readiness type/route/client and `capturePermitted` semantics

- `src/readiness/types.ts:115-123` — `ReadinessStatus = { state: "ready"
  | "blocked"; supported: boolean; fresh: boolean; capturePermitted:
  boolean; reasons: VerificationReason[]; checkedAt: string; expiresAt?:
  string }`.
- `src/readiness/types.ts:132` — `READINESS_SCHEMA_VERSION =
  "rehearsal-v3.v1"`; `types.ts:135-138` — `ApiResponse<T> = {
  schemaVersion: typeof READINESS_SCHEMA_VERSION; data: T }`.
- `src/readiness/verify.ts:90` (`verifyReadiness`) is confirmed
  **unmodified** by this commit (`git diff` touches no line of it — §8):
  it remains the sole production source of a `ReadinessStatus`.
  `verify.ts:246-255` proves the canonical invariant this member's
  runtime validator (`src/readiness/runtimeContract.ts`) re-derives and
  enforces at a UI boundary: `fresh` and `capturePermitted` are each set
  to the exact same `isReady` boolean as `state === "ready"`; `reasons`
  is empty if and only if `isReady`; `supported` is forced `true`
  whenever `isReady`; and `expiresAt` is present whenever every
  timestamp parsed, which is guaranteed whenever `isReady`. No other
  combination of these fields (e.g. `capturePermitted: true` with
  `supported: false`, or with a non-empty `reasons` array) is a decision
  `verifyReadiness` could ever produce.
- `app/api/readiness/route.ts:1-29` — `GET /api/readiness`, a thin
  adapter over `readinessEnvelope()`/`verificationUnavailableEnvelope()`
  (`src/readiness/readiness.ts:40,57`), unchanged by this commit.
- **No readiness network client exists in this product**, and this
  member does not add one. `grep -rn "fetch(" app src tests` (excluding
  `node_modules`) before and after this commit returns zero matches.
  The only existing *consumer* of the readiness domain outside the route
  itself is `app/page.tsx`, which calls `readinessEnvelope()`
  (`src/readiness/index.ts:16`) directly, in-process, as a Server
  Component — never over HTTP.
  **Correction (remediation pass, this commit):** the first take of this
  member left `app/page.tsx` as a *statically prerenderable* route
  segment: `next build`'s own route summary (originally recorded in
  this document's §10) reported `○ /` ("Static") beside `ƒ
  /api/readiness` ("Dynamic") — i.e. the API route was already correctly
  dynamic, but the setup page itself was not, meaning Next.js could cache
  a single build-time `readinessEnvelope()` decision in the served HTML
  indefinitely, bypassing exactly the freshness/staleness fail-closed
  guarantee this ticket requires, and silently diverging the page from
  the route it claims to "never disagree" with. `app/page.tsx` now
  declares `export const dynamic = "force-dynamic"` (`app/page.tsx:15`),
  the standard Next.js App Router route-segment config for opting a
  segment out of static generation, and wraps its `readinessEnvelope()`
  call in the same try/catch → `verificationUnavailableEnvelope()`
  fallback `app/api/readiness/route.ts:25-31` already applies around the
  identical call, so the page can no longer diverge from the route's own
  fail-closed failure boundary either (`app/page.tsx:46-51`). This
  remains an in-process call, not a browser-side `fetch`/polling
  boundary: MAMBO-69249-03's own spec basis (`spec.md:248`, "...the
  browser also reconciles the authoritative session snapshot on the
  relay heartbeat interval...") scopes *polling/reconciliation* to the
  authenticated session-status channel (§4 below), not to this
  disclosure-first setup increment, whose own Technical section never
  mentions a readiness poll interval; introducing a client-side
  fetch/polling loop would be scope creep this ticket's own
  "Cross-Boundary Impact" explicitly rules out ("Does not alter session
  authority ownership or introduce relay integration"). `tests/setupRouteIntegration.test.tsx`
  now additionally covers the failure-boundary parity directly (mocking
  `readinessEnvelope` to throw and asserting the page falls back to the
  same `verification_unavailable` envelope the route's own
  failure-boundary test, `tests/readinessRoute.test.ts`'s "GET
  /api/readiness — failure boundary" describe block, asserts for the
  route).
- `src/readiness/runtimeContract.ts` (new, this commit):
  `evaluateRuntimeReadiness(envelope: unknown, clock: Clock =
  systemClock): EvaluatedReadiness` is the sole runtime boundary that
  accepts an untyped envelope (a `RuntimeReadinessEnvelope = {
  schemaVersion: string; data: unknown }`) and either rejects it (`{
  kind: "invalid" }`) or returns a trusted `ReadinessStatus` tagged
  `"permitted"` (coherently `capturePermitted: true`) or `"blocked"`
  (coherently not permitting, including a structurally/coherently ready
  decision whose `expiresAt` has already passed relative to `clock` —
  added this remediation pass, `runtimeContract.ts:173-190`: the first
  take never parsed or compared `checkedAt`/`expiresAt` against any
  clock at all, so a `ReadinessStatus` that was genuinely permitted the
  instant the server computed it stayed permitted at this boundary
  forever, regardless of how much time had actually passed — exactly
  the staleness this ticket's Technical section requires failing closed
  for). It imports only `./types`, `./clock`, and `./timestamp` (no
  runtime dependency on `signature.ts`'s `node:crypto` import), so it is
  safe to import from the `"use client"` `CaptureSetup` component
  without bundling server-only code into the browser build (confirmed:
  `npm run build`'s `.next/static` output contains no
  `createPublicKey`/`node:crypto` reference — §8).

## 4. Authenticated MAMBO-69249-04 current-session snapshot/recovery contract

- **Route:** `GET /api/sessions/{id}/recovery`
  (`app/api/sessions/[id]/recovery/route.ts:15-29`), committed by
  MAMBO-69249-04-01 (merged ahead of this member; confirmed importable
  — `src/sessions/index.ts` and `src/sessions/sessionService.ts` both
  resolve cleanly, and `npm run build`/`npm test` both pass with this
  route present, §8).
- **Authentication mechanism:** a session-scoped, path-scoped,
  `HttpOnly`/`Secure`/`SameSite=strict` cookie named
  `rehearsal_recovery_{sessionId}`
  (`src/sessions/sessionService.ts:15-17,18-20`,
  `recoveryCookieName`/`recoveryCookiePath`), read via
  `request.cookies.get(recoveryCookieName(sessionId))?.value`
  (`app/api/sessions/[id]/recovery/route.ts:17`) — **not** a bearer
  token/Authorization header and **not** the separate
  browser-session-admission cookie
  (`BROWSER_ADMISSION_COOKIE_NAME`, `src/sessions/browserAdmission.ts`)
  that authorizes only session *creation* (route docstring,
  `app/api/sessions/[id]/recovery/route.ts:11-13`, confirmed against
  `src/sessions/sessionService.ts:172-199`'s `recoverSession`, which
  reads only the cookie value its caller supplies).
- **Response envelope:** `ApiSuccessBody<{ snapshot: SessionSnapshot;
  currentCapability: string | null }>`
  (`src/sessions/sessionService.ts:160-161`, where `ApiSuccessBody<T> = {
  schemaVersion: string; data: T }`, `sessionService.ts:23`); a
  rejection returns `ApiErrorBody = { schemaVersion: string; error: {
  code: string; message: string } }` (`sessionService.ts:22`) with code
  `recovery_rejected` at HTTP 401 for every failure variant (missing,
  cross-session, expired, or revoked credential — `sessionService.ts:178-199`
  all return the identical generic shape, by design, so no variant
  discloses whether the targeted session exists).
- **Exported type / import path:** `SessionSnapshot` is defined at
  `src/sessions/types.ts:68-83` and re-exported at
  `src/sessions/index.ts:8` (within the `export type { ... } from
  "./types"` block, `index.ts:1-13`); the one importable path this and
  every later member must use is `@/src/sessions` (the barrel), exactly
  as `app/api/sessions/[id]/recovery/route.ts:2` already imports
  `recoverSession`/`recoveryCookieName` from it.
- **Invalidation-related semantics:** `recoverSession` is explicitly
  documented and implemented as **read-only** — it "never mutates
  lifecycle state" (`sessionService.ts:166`'s docstring) and
  performs only "binding/expiry/revocation/integrity" checks
  (`app/api/sessions/[id]/recovery/route.ts:7-9`). **No cutoff,
  authorization-loss, or push-invalidation semantics are committed
  anywhere in this contract or anywhere else in this product** (see §5:
  no status-channel/reconciliation mechanism exists at all yet). This
  ticket's own Technical section states: "This member inspects and
  documents the committed contract but does not yet issue browser
  status requests" — consistent with that, `CaptureSetup` neither calls
  nor imports anything from `src/sessions` at runtime (only a
  type-only, compile-time-erased import of `MediaSelection` from
  `src/sessions/types.ts`, confirmed by `npm run build`'s client bundle
  containing no session/capability/credential-authority code — §8); no
  session-status polling, heartbeat, or reconciliation loop is
  implemented by this member. Per this ticket's own gating instruction
  ("If the required MAMBO-69249-04 contract is absent, incompatible, or
  lacks cutoff/authorization-loss semantics, do not invent a
  substitute... document the missing committed contract... the
  downstream capture members remain blocked"): **the cutoff/
  authorization-loss half of the required MAMBO-69249-04 contract is
  not yet committed.** This commit documents that absence precisely and
  adds no substitute invalidation mechanism of its own; the downstream
  capture-controller members (MAMBO-69249-03-02 onward), which do need
  live invalidation delivery, remain blocked on that still-missing
  contract half, exactly as this ticket directs.

## 5. Current status-channel/reconciliation mechanism

**Absent.** `grep -rn "heartbeat\|reconcil\|status-channel\|statusChannel\|invalidat" products/video-call-evaluation-v3/{src,app}` (excluding this commit's own new files/docstrings referencing the *absence*) returns zero production implementation matches: `spec.md:246-248` describes the architecture's *intended* "authenticated server-to-browser session-status channel" and 15-second heartbeat reconciliation, but no code under `src/` or `app/` implements it. This member introduces none either (§4): it is explicitly out of this increment's scope per this ticket's own "Live seams" section, which assigns heartbeat/invalidation wiring to later members.

## 5b. Absence of a v3 relay-input boundary

**Absent.** `grep -rniE "websocket|rtcpeerconnection|relay" --include="*.ts" --include="*.tsx" products/video-call-evaluation-v3/{app,src}` returns exactly three matches, every one a docstring that only *names* "relay" while explicitly disclaiming or deferring it, never implementing it: `app/page.tsx:44` ("...session creation, or relay integration is introduced by this member"), `src/sessions/admission.ts:56` (a forward-looking comment, "...the session for later relay authorization bounding"), and `src/sessions/settlementGrace.ts:12` (citing `spec.md`'s relay-heartbeat timeout row for an unrelated settlement-grace constant). No WebSocket server or client, no `RTCPeerConnection`, no provider-relay adapter, and no module under `src/` or `app/` accepts, forwards, authorizes, or terminates audio/video/frame input toward a relay of any kind. `spec.md:143-144` ("Browser → Server-controlled Realtime Relay — Audio chunks and permitted sampled visual frames, only for active authorized sources") and the design manifest's "Server-Controlled Realtime Relay" component (`spec.md:643`) describe this boundary as architecture-*intended*, not yet committed. This member introduces none either: it adds only disclosure UI (`CaptureSetup.tsx`, §9) and a readiness-envelope runtime validator (`runtimeContract.ts`, §3) — never a relay client, WebSocket connection, media/frame transport, or any other input path toward a relay — consistent with this ticket's own "Cross-Boundary Impact" ("Does not alter session authority ownership or introduce relay integration").

## 6. Browser exception semantics and supported-browser policy

**Absent.** No code anywhere in `products/video-call-evaluation-v3/` references `getUserMedia`, `getDisplayMedia`, `NotAllowedError`, `NotFoundError`, `OverconstrainedError`, `DOMException`, or any browser-compatibility/feature-detection table (`grep -rn` for each of those terms across `app/`, `src/`, `tests/` returns zero matches other than this document and `README.md`'s new section, both added by this commit). This member calls no media API and classifies no browser exception: that classification work belongs to the capture-acquisition members this ticket blocks (MAMBO-69249-03-02 onward, per `MAMBO-69249-03.md`'s own "Required change": "Require explicit `capturePermitted === true` and participant action before media APIs are invoked"). No substitute browser-support policy is invented here.

## 7. Production singleton wiring

- `src/sessions/productionSingletons.ts:14` — `export const
  productionDependencies = createProductionDependencies();`, one
  process-lifetime in-memory store set, consumed by
  `app/api/readiness/route.ts:4`, `app/api/sessions/route.ts`, and
  `app/api/sessions/[id]/recovery/route.ts:3`. This member adds no new
  singleton and does not import `productionSingletons.ts` from any new
  file (`CaptureSetup.tsx`/`runtimeContract.ts` import nothing from
  `src/sessions` at runtime — §4).
- `src/readiness/readiness.ts` has no analogous singleton: `readinessEnvelope()`
  (`readiness.ts:40`) is a stateless factory called fresh on every
  invocation (`createProductionVerificationInput`, `verify.ts:262-275`,
  reads only always-absent sources each call) — unchanged by this
  commit.

## 8. Modified-file list and lock-file status

`git status --short` immediately before this commit (after every change
in this member, run from the repository root):

```
 M products/video-call-evaluation-v3/README.md
 M products/video-call-evaluation-v3/app/page.tsx
 M products/video-call-evaluation-v3/src/readiness/index.ts
 M products/video-call-evaluation-v3/src/readiness/types.ts
?? products/video-call-evaluation-v3/app/components/CaptureSetup.tsx
?? products/video-call-evaluation-v3/docs/mambo-69249-03-verified-facts.md
?? products/video-call-evaluation-v3/src/readiness/runtimeContract.ts
?? products/video-call-evaluation-v3/tests/captureSetup.test.tsx
?? products/video-call-evaluation-v3/tests/readinessRuntimeContract.test.ts
?? products/video-call-evaluation-v3/tests/setupRouteIntegration.test.tsx
```

No other path under the repository (including `config/test-commands.v2.toml`,
`.lockedfiles`, `package.json`, `package-lock.json`, `vitest.config.ts`,
`tsconfig.json`, and every file under `src/sessions/`) is created,
modified, or deleted by this commit. `.lockedfiles` (§1) matches no path
touched here.

Exact changes to pre-existing files:

- `README.md`: a new "Disclosure-first readiness setup
  (MAMBO-69249-03-01)" section, appended after the existing
  MAMBO-69249-04-01 section, in the same per-member documentation
  pattern every prior section already follows.
- `app/page.tsx`: adds one import and one additional rendered component
  (`<CaptureSetup response={response} />`, after the unchanged
  `<ReadinessNotice response={response} />`). **Remediation pass
  (this commit, superseding the paragraph below as originally
  written):** also adds `export const dynamic = "force-dynamic"`
  (`app/page.tsx:18`, §3) and wraps the `readinessEnvelope()` call in
  the same try/catch → `verificationUnavailableEnvelope()` fallback the
  API route already applies (`app/page.tsx:46-52`, §3): the envelope
  passed to both components is no longer byte-identical to the original
  commit, which called `readinessEnvelope()` unconditionally with no
  per-request re-rendering guarantee and no failure boundary.
- `src/readiness/types.ts`: adds `ALL_VERIFICATION_REASONS` (a
  `satisfies readonly VerificationReason[]` literal array mirroring the
  `VerificationReason` union, for runtime reason-code validation); no
  existing type or value is changed.
- `src/readiness/index.ts`: adds the re-export of
  `ALL_VERIFICATION_REASONS` and of `runtimeContract.ts`'s
  `evaluateRuntimeReadiness`/`RuntimeReadinessEnvelope`/
  `EvaluatedReadiness`; every existing export is unchanged.

**Remediation pass (this commit) — summary of the fixes applied against
review findings `runtime-readiness-bypassed`, `expired-readiness-permitted`,
`placeholder-provider-disclosures`, and `missing-relay-input-fact`:**

- `app/page.tsx`: static-prerendering bypass closed (`dynamic =
  "force-dynamic"`) and failure-boundary parity with the API route added
  (§3).
- `src/readiness/runtimeContract.ts`: `evaluateRuntimeReadiness` now
  takes an optional `clock` (default `systemClock`) and fails closed
  (`"blocked"`) once a structurally/coherently ready decision's
  `expiresAt` has passed relative to that clock, and fails closed
  (`"invalid"`) for a non-canonical/unparseable `checkedAt`/`expiresAt`
  (§3).
- `app/components/CaptureSetup.tsx`: the provider-destination and
  provider-data-control disclosures now name the actual configured
  provider (OpenAI Realtime API, `spec.md:89,123,146`) and the actual
  two data-control conditions this product's verification gate
  supports (zero data retention / no-training, `verify.ts:19` /
  `spec.md`'s `RehearsalProviderGate` model's `SupportedPrivacyConditions
  == {"zdr", "no_training"}`), rather than generic "configured interview
  provider" wording and a hedged "for example" list (§9).
- `docs/mambo-69249-03-verified-facts.md` (this file): adds §5b,
  establishing the absence of a v3 relay-input boundary with
  `file:line`/grep citations, and updates §3/§9/§10 to match the fixes
  above.
- `tests/readinessRuntimeContract.test.ts`, `tests/captureSetup.test.tsx`,
  `tests/setupRouteIntegration.test.tsx`: extended with deterministic
  clock-injected (or real-clock-relative) expiry coverage, malformed-
  timestamp coverage, and a page-level failure-boundary test mirroring
  `tests/readinessRoute.test.ts`'s route-level one (§2, §10). The
  pre-existing `READY` fixtures in `tests/captureSetup.test.tsx` and
  `tests/setupRouteIntegration.test.tsx` — which have no clock-injection
  seam available to them (`CaptureSetup`/`Page` evaluate readiness
  against the real system clock, matching production) — were changed
  from a hardcoded `2026-01-01` instant to `Date.now()`-relative
  instants: the hardcoded fixture was not a weakened assertion but was
  itself the defect the new clock check exposed (it had already gone
  stale relative to the real clock these tests run under today,
  2026-12-15, which is exactly why `evaluateRuntimeReadiness` previously
  needed no clock check to still report `"permitted"` for it).

## 9. Production setup surface

- `app/components/CaptureSetup.tsx` (new): a `"use client"` component.
  Always renders six disclosures (`disclosure-microphone`,
  `disclosure-camera`, `disclosure-screen-share`,
  `disclosure-provider-destination`, `disclosure-retention`,
  `disclosure-provider-data-control` — one per required disclosure
  topic) ahead of any interactive control in document order. Calls
  `evaluateRuntimeReadiness(response)` and mounts the interactive
  camera/screen selection controls (`SourceSelectionControls`) **only**
  when the result is `{ kind: "permitted" }`; otherwise renders a single
  `role="status"` blocked/unavailable notice (`capture-setup-blocked`)
  and no interactive control element at all. Source selection is local
  React state only (`useState<MediaSelection>`); no browser storage API
  (`localStorage`/`sessionStorage`/IndexedDB/cookies) is read or written
  by this component (asserted directly: `tests/captureSetup.test.tsx`'s
  "never calls a browser persistence API" test spies on
  `localStorage.setItem`/`sessionStorage.setItem` and asserts neither is
  ever called while rendering or toggling selections).
- **Remediation pass (this commit):** the `disclosure-provider-destination`
  and `disclosure-provider-data-control` entries (`CaptureSetup.tsx`'s
  `DISCLOSURES` array) now name the actual configured provider — "the
  OpenAI Realtime API" (`spec.md:89,123,146`, "Realtime Relay ↔ OpenAI
  Realtime API") — as the provider destination, and state, as an actual
  requirement rather than a hedged "for example" list, that capture is
  permitted only once verification confirms one of this product's two
  actually-supported data-control conditions: zero data retention (ZDR)
  or no-training (`verify.ts:20` declares `SUPPORTED_PRIVACY_CONDITIONS =
  new Set(["zdr", "no_training"])`, matching `spec.md`'s
  `RehearsalProviderGate` model's `SupportedPrivacyConditions ==
  {"zdr", "no_training"}`).

## 10. Command evidence

Commands executed from `products/video-call-evaluation-v3/` on
2026-12-15, after every change in this commit (including the
remediation pass):

| Command | Result |
|---|---|
| `npm ci` | Success — 206 packages, 0 vulnerabilities (`package.json`/`package-lock.json` byte-identical to this commit's parent). |
| `npm audit --audit-level=high` | Success — 0 vulnerabilities. |
| `npm test` (`node scripts/run-formal-model.mjs && vitest run`) | Success — formal-model runner unchanged (`reachableStateCount: 2049`, `uncoveredDeclaredActions: []`, `invariantHolds: true`, exit 0); **21 Vitest test files, 266 tests, all passing** (was 18 files / 214 tests before the original MAMBO-69249-01/-02/-04 members; this member's original take added +3 new files / +43 new tests; this remediation pass added +9 more tests to those same 3 files, for 266 total — `tests/readinessRuntimeContract.test.ts` (27, +6: clock-based expiry, boundary, malformed-timestamp, default-clock-fail-closed coverage), `tests/captureSetup.test.tsx` (19, +1: component-level expiry), `tests/setupRouteIntegration.test.tsx` (6, +2: route-level expiry, page/route failure-boundary parity)). Every pre-existing test file, including `tests/homePageRender.test.tsx` and `tests/readinessNotice.test.tsx`, passes unmodified. |
| `npm run lint` (`tsc --noEmit`) | Success — no type errors across the whole product, including every new/changed file. |
| `npm run build` (`next build`) | Success — route summary **changed by this remediation pass**: `/` is now `ƒ` (Dynamic, was `○`/Static — the `runtime-readiness-bypassed` defect this fixes), alongside the unchanged `○ /_not-found`, `ƒ /api/readiness`, `ƒ /api/sessions`, `ƒ /api/sessions/[id]/recovery`; `grep -rl "createPublicKey\|node:crypto" .next/static` still returns zero matches, confirming `CaptureSetup`'s client bundle never pulls in `src/readiness/signature.ts`'s `node:crypto`-backed adapter or any `src/sessions` runtime code. |

No new runtime dependency: confirmed by `git status --short package.json
package-lock.json` reporting no changes to either file.

## 11. Second remediation pass (review findings `readiness-expiry-does-not-revoke-rendered-controls`, `integration-still-mocks-readiness-factory`)

This HOLD's two findings are addressed below, each with its root cause,
defect class, and sibling-instance sweep result (fix-stage "Investigate
before you patch" discipline).

- **`readiness-expiry-does-not-revoke-rendered-controls`.** Root cause:
  `evaluateRuntimeReadiness` (`src/readiness/runtimeContract.ts:87-193`)
  is a pure function re-evaluated only when something calls it again; the
  first remediation pass (§3, §10) correctly added clock-based expiry
  rejection *inside* that function, but never added anything that calls
  it again once `CaptureSetup` had already rendered with a permitted
  decision and mounted `SourceSelectionControls` — a classic
  "validated once at the boundary, never re-validated for a
  long-lived mount" defect, the same class as a session/token check that
  only runs on initial page load. Sibling sweep: `CaptureSetup.tsx` is
  the only component in this product that renders interactive controls
  gated on a readiness decision with a bounded `expiresAt`
  (`ReadinessNotice.tsx` only ever displays status text, never gates an
  interactive control, so it has no analogous defect); no other sibling
  instance exists in the current tree. Fix:
  `app/components/CaptureSetup.tsx:71-94` now derives `permittedExpiresAt`
  from the currently evaluated decision and schedules a real-clock
  `setTimeout` for exactly the remaining time until that instant; firing
  it forces one re-render, which recomputes
  `evaluateRuntimeReadiness(response)` against the (now later) real
  clock — the same sole runtime authority, not a duplicated expiry
  check — and the already-coherent clock-based rejection in
  `runtimeContract.ts` demotes the decision to `"blocked"`, unmounting
  `SourceSelectionControls`. Verified by a new regression test,
  `tests/captureSetup.test.tsx`'s "revokes already-mounted capture
  controls once the permitted decision's expiresAt is reached, with no
  new response prop" (fake timers, no new `response` prop ever
  supplied): confirmed to fail against the pre-fix component
  (`queryAllByRole("checkbox")` returned 2, not 0) and pass against the
  fix.
- **`integration-still-mocks-readiness-factory`.** Root cause: the first
  remediation pass's integration test exercised `app/page.tsx` (a real
  production consumer) against a mocked `readinessEnvelope()` domain
  factory, which is a legitimate repository-controlled-response pattern
  for *that* consumer, but the ticket's Live Seams section additionally
  requires the *route* path (`app/api/readiness/route.ts`) itself to be
  traversed, and `app/page.tsx` never calls that route (§3: it calls the
  shared domain factory directly, in-process — this product has no
  browser-side readiness fetch client, confirmed absent again this pass
  by the same `grep -rn "fetch(" app src tests` check, zero matches) —
  so no existing test in this file ever invoked the route handler's own
  request/response boundary (its `NextResponse.json(...)` serialization,
  HTTP status, and JSON (de)serialization a real network response would
  go through). Defect class: "integration test labeled as covering a
  boundary it never actually calls" — the test asserted real behavior of
  one real seam (`app/page.tsx` + the domain factory) but was offered as
  coverage of a different, uncalled seam (the route). Sibling sweep:
  `tests/readinessRoute.test.ts` already exercises `GET
  /api/readiness` directly and is unaffected; no other test file in this
  member claims route-path coverage it does not deliver. Fix:
  `tests/setupRouteIntegration.test.tsx` adds a new describe block,
  "production readiness route integration — mounts the real
  CaptureSetup against GET /api/readiness's actual HTTP response", whose
  `renderCaptureSetupFromReadinessRoute` helper mocks only the domain
  factory (identical repository-controlled-response pattern), then calls
  the real, committed `GET` export of `app/api/readiness/route.ts` with
  a real `NextRequest`, asserts HTTP 200 / `application/json`, and
  renders the real `CaptureSetup` component directly against that
  handler's own `await response.json()` body — never a hand-constructed
  envelope — covering the ready/blocked/malformed/unsupported-schema/
  failure-boundary cases. This both traverses the named route file and
  exercises its real request/response boundary, closing exactly the gap
  the finding cited.

Re-audit of this ticket's Validation/Live-Seams requirements after both
fixes (not just the two findings): "Add deterministic tests covering
disclosure rendering, disclosure-before-enabled-controls ordering,
ready-state enablement, and blocked/malformed readiness disablement" —
still satisfied, unchanged from §2/§9 plus the two additions above;
"Add an integration test that exercises the committed application setup
route and its actual readiness consumer with a repository-controlled
response" — now satisfied by both the pre-existing `app/page.tsx`
describe block and the new route-path describe block; "Preserve existing
test registration and command behavior" — `package.json`,
`vitest.config.ts`, `tsconfig.json`, and `config/test-commands.v2.toml`
remain untouched by this pass (confirmed by `git status --short` below).

Command evidence, re-run after this pass, from
`products/video-call-evaluation-v3/`:

| Command | Result |
|---|---|
| `npm ci` | Success — 206 packages, 0 vulnerabilities; `package.json`/`package-lock.json` unchanged. |
| `npm test` (`node scripts/run-formal-model.mjs && vitest run`) | Success — formal-model runner unchanged (`invariantHolds: true`, exit 0); **21 Vitest test files, 272 tests, all passing** (was 266 before this pass; +1 expiry-revocation test in `tests/captureSetup.test.tsx` (20 total), +5 route-path integration tests in `tests/setupRouteIntegration.test.tsx` (11 total)). Every other pre-existing test file passes unmodified. |
| `npm run lint` (`tsc --noEmit`) | Success — no type errors. |
| `npm run build` (`next build`) | Success — route summary unchanged from §10 (`ƒ /`, `ƒ /api/readiness`, `ƒ /api/sessions`, `ƒ /api/sessions/[id]/recovery`, `○ /_not-found`); `grep -rl "createPublicKey\|node:crypto" .next/static` still returns zero matches. |

`git status --short` immediately before this pass's commit shows only
the three files this pass actually changed:

```
 M products/video-call-evaluation-v3/app/components/CaptureSetup.tsx
 M products/video-call-evaluation-v3/tests/captureSetup.test.tsx
 M products/video-call-evaluation-v3/tests/setupRouteIntegration.test.tsx
```

No other path is touched; `.lockedfiles` (§1) matches none of them.
