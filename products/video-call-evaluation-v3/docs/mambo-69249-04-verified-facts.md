# Verified facts — MAMBO-69249-04-01 session admission, capability, and recovery authority

**Ticket:** MAMBO-69249-04-01 ("Verify Product Seams and Implement
Admission, Capability, and Recovery Authority"), the first of three
decomposed increments of member ticket `MAMBO-69249-04`
(`docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-04.md`),
epic `MAMBO-E-02-rehearsal-v3`, program `01a272c9-1aaa-7d78-a58d-8a4c3962b161`.
Blocks MAMBO-69249-04-02/-03; depends on MAMBO-69249-02 (committed).

**Date of verification:** 2026-12-15. All repository inspection, command
execution, and test authoring recorded below was performed on this date,
from the repository checkout at this commit's parent, following the
same no-inference, `file:line`-cited discipline
`docs/mambo-69249-02-verified-facts.md` and `docs/verified-facts.md`
established for this product.

## 1. Repository grounding (ticket Technical step 1)

### 1.1 `package.json`, toolchain, module resolution

- `package.json:5-10` — scripts: `"dev": "next dev"`, `"build": "next
  build"`, `"start": "next start"`, `"test": "node
  scripts/run-formal-model.mjs && vitest run"`, `"lint": "tsc --noEmit"`.
  This member adds **no new script** and **no new dependency**: `git
  diff` against this commit's parent shows `package.json` and
  `package-lock.json` byte-identical (confirmed by `git status --short`
  reporting neither path as modified — §6 below).
- `tsconfig.json:2,9,12,20-24` — `"strict": true`, `"moduleResolution":
  "bundler"`, `"paths": { "@/*": ["./*"] }`. Every new module this member
  adds is imported the same way existing modules are: a relative import
  within `src/sessions/*` (e.g. `src/sessions/admission.ts` imports
  `../readiness/clock`), and the `@/`-prefixed alias from test files and
  route handlers (e.g. `app/api/sessions/route.ts` imports
  `@/src/sessions`), exactly mirroring `app/api/readiness/route.ts:2`'s
  existing `@/src/readiness` import.
- `vitest.config.ts:11,19-22` — `test: { environment: "node" }` (no DOM
  by default) and the same `"@"` alias wired to vitest's `resolve.alias`.
  No test this member adds opts into `jsdom`: every new test is a plain
  Node-environment unit/route test, like
  `tests/readinessRoute.test.ts`/`tests/readiness.test.ts` already were.
- `config/test-commands.v2.toml:75-101` — the v3 registration
  (`npm ci`/`npm test`/`npm run lint`/`npm run build`, all at
  `cwd = "products/video-call-evaluation-v3"`) already exists and already
  runs every command this ticket's "Validation"/"Acceptance Criteria"
  sections require. **No change made to this file.**
- `.lockedfiles:1-15` (repository root) — read in full. No glob matches
  any path under `products/video-call-evaluation-v3/`. No locked path is
  created, modified, or deleted by this commit.

### 1.2 MAMBO-69249-02 provider-gate model, runner, readiness modules (reused, not re-implemented)

- `src/readiness/verify.ts:90` — `export function verifyReadiness(input:
  VerificationInput): ReadinessStatus` is the **sole** canonical
  provider-verification decision function (confirmed unchanged by this
  commit: `git diff` touches no line of `verify.ts`). This member's
  `src/sessions/admission.ts:64` (`evaluateSessionAdmission`) calls this
  exact function with a server-assembled `VerificationInput` — the only
  production-code call site this member adds that can ever produce a
  `ReadinessStatus`; grep confirms no second implementation of
  signature/binding/privacy/freshness logic exists anywhere under
  `src/sessions/`.
- `src/readiness/verify.ts:47-53` — the `VerificationInput` shape this
  member's `admission.ts` constructs field-for-field:
  `attestation`/`liveFacts`/`signatureVerificationAdapter`/`clock`/
  `capturePolicy`. `capturePolicy` (`src/readiness/capturePolicy.ts:9-12`:
  `{ selectedMaxDurationSeconds, settlementGraceSeconds }`) is where this
  member supplies the request's `maxDurationSeconds` together with the
  configured settlement grace (`src/sessions/settlementGrace.ts:19-21`) —
  the exact mechanism `verify.ts:236-244` already implements for
  `insufficient_remaining_freshness`; this member supplies a different
  `selectedMaxDurationSeconds` input to the same existing mechanism, it
  does not add a second one.
- `src/readiness/verify.ts:257` — `expiresAt` is populated on the
  returned `ReadinessStatus` only when every timestamp parsed (i.e.
  exactly when `capturePermitted` can be `true`). `src/sessions/
  sessionService.ts:106,118-126` reads this field (after confirming
  `readiness.capturePermitted` and `readiness.expiresAt !== undefined`)
  and threads it into `repository.createSession`'s
  `supportingVerificationExpiresAt` input
  (`src/sessions/repository.ts:34-41`) — "persist the authoritative
  supporting verification-decision expiry on the session."
- `src/readiness/clock.ts:8-18` — `Clock`/`systemClock`/`createFixedClock`
  reused **unchanged** (not copied) by `src/sessions/admission.ts:1-2,40`
  and every other session-domain module that needs a clock. No second
  clock abstraction is introduced anywhere in `src/sessions/`.
- `src/readiness/signature.ts:42` (`createEd25519SignatureVerificationAdapter`)
  and `src/readiness/liveFacts.ts:36,48`
  (`loadLiveProviderFacts`/`loadRuntimeAttestation`, both always `null` in
  production — `docs/mambo-69249-02-verified-facts.md` §3.1) are reused
  unchanged as this member's own production admission sources
  (`src/sessions/admission.ts:40-48`,
  `createProductionAdmissionSources`). Consequence (verified by
  `tests/sessions/admission.test.ts`'s `"production admission sources
  fail closed"` case and re-confirmed live by `npm test`, §6): **every
  production `POST /api/sessions` request is rejected with
  `verification_rejected`/`live_provider_facts_absent` today**, exactly
  mirroring `GET /api/readiness`'s own documented fail-closed baseline —
  this member does not and cannot change that baseline (live deployment
  authority remains deferred to MAMBO-69249-09).
- `src/readiness/types.ts:104` — `READINESS_SCHEMA_VERSION =
  "rehearsal-v3.v1"`. Reused verbatim (not re-declared) as
  `src/sessions/requestValidation.ts:12`'s `SESSIONS_SCHEMA_VERSION`, per
  `spec.md:410-412`'s "Common request/response `schemaVersion`" — one
  product-wide envelope version.

## 2. API envelope, route-handler, cookie, and error conventions (ticket Technical step 1)

- `src/readiness/types.ts:107-110` (`ApiResponse<T> = { schemaVersion;
  data: T }`) and `app/api/readiness/route.ts:27,29`
  (`NextResponse.json(readinessEnvelope())` /
  `NextResponse.json(verificationUnavailableEnvelope())`) are the only
  pre-existing v3 route/envelope precedent. **No prior v3 route ever
  returned a non-200 status or an error-shaped body** — grep of
  `app/api/readiness/route.ts` finds no second-branch status code. This
  member therefore **establishes** (does not discover) the error-envelope
  counterpart this ticket's routes need:
  `src/sessions/sessionService.ts:22` (`ApiErrorBody = { schemaVersion;
  error: { code; message } }`), modeled directly on the same
  `schemaVersion`-first shape as the existing success envelope rather
  than inventing an unrelated shape, with per-rejection codes
  (`unauthenticated_admission`, `unsupported_schema_version`,
  `invalid_request`, `verification_rejected`,
  `configuration_unavailable`, `recovery_rejected`) returned via the
  correct HTTP status (401/400/403/503/401) at each exact rejection
  branch (`src/sessions/sessionService.ts:76-199`).
- No prior v3 route reads or sets a cookie: `app/api/readiness/route.ts`
  before this commit took `_request: Request` and never read it (`git
  diff` shows the prior parameter was literally named `_request` and
  unused). This member is the first in this product to read/set cookies,
  using Next's own `NextRequest.cookies.get(...)`/
  `NextResponse.cookies.set(...)` seam directly (verified by a scratch
  script during implementation: `new NextRequest(url, {headers:
  {cookie: "a=1"}}).cookies.get("a")` returns `{name:"a",value:"1"}`;
  `response.cookies.set("__Host-x","v",{httpOnly:true,secure:true,
  sameSite:"strict",path:"/"})` serializes to `Set-Cookie: __Host-x=v;
  Path=/; Secure; HttpOnly; SameSite=strict`) — no new dependency, no
  hand-rolled cookie parser.
- Dynamic route param convention: this Next.js version (`next@16.5.1`,
  `package.json:6`) requires `params: Promise<{...}>` (confirmed by
  `node_modules/next/dist/shared/lib/utils.d.ts` declaring `params` as a
  `Promise` in its route-module `PageProps`/context types); this member's
  only dynamic route, `app/api/sessions/[id]/recovery/route.ts:15`,
  `await`s `context.params` accordingly.
- `products/video-call-evaluation/app/api/evaluate/route.ts:67-83`
  (`failure(message, reason, attemptId)` → `{error:{code,message,
  retryable,attemptId}}`, status via a second `NextResponse.json(...,
  {status})` argument) is the only pre-existing *error*-response
  convention anywhere in the repository's Next.js products, inspected for
  comparison only: it is a **different product** (`video-call-evaluation`,
  not `-v3`) with its own independent `package.json`/schema conventions
  (no `schemaVersion` envelope at all), so this member does not import or
  literally copy its shape — only the general pattern "status code +
  `error: {code, message}`" is carried over, adapted to v3's own
  `schemaVersion`-first envelope.

## 3. Existing test fixtures, fake clocks, and request/response helpers (ticket Technical step 1)

- `src/readiness/clock.ts:17-19` (`createFixedClock`) reused directly by
  every new unit test (`tests/sessions/*.test.ts`) — no second fake-clock
  implementation is introduced.
- `tests/fixtures/verificationInput.ts:46-100`
  (`VALID_FIXTURE_ATTESTATION`, `createMatchingLiveFacts`,
  `SUFFICIENT_CAPTURE_POLICY`, `ALWAYS_VALID_SIGNATURE_ADAPTER`,
  `createInMemoryKeyDirectory`, `createInMemoryRevocationLookup`) and
  `tests/fixtures/signatureVectors.ts:23-31`
  (`FIXTURE_ATTESTATION_FIELDS`, with `issuedAt`/`expiresAt` exactly 300
  seconds apart) are reused unchanged by `tests/sessions/admission.test.ts`,
  `tests/sessions/sessionService.test.ts`, and
  `tests/sessionsRouteAccepted.test.ts` to exercise the one production
  call path (`verifyReadiness`) this member's admission module invokes —
  no second, parallel "always valid" fixture set is invented.
- `tests/readinessRoute.test.ts:1-12` (`buildRequest`,
  `vi.doMock("@/src/readiness", ...)` + fresh `await import(...)` to
  exercise a route's failure boundary) is the established
  route-level-integration-test pattern. This member's
  `tests/sessionsRouteAccepted.test.ts` follows the identical pattern
  (`vi.doMock("@/src/sessions/productionSingletons", ...)` + fresh
  `await import(...)` for the three route modules) to exercise the
  accepted-admission path against injected deterministic fixtures,
  exactly this ticket's "Live seams" instruction: "Inject a deterministic
  test key through the authority interface" / "Provider-gate/readiness
  seam stubbed by deterministic tests."
  `tests/readinessRoute.test.ts`'s own `buildRequest` helper is updated
  (not duplicated) in this commit to construct a real `NextRequest`
  (`tests/readinessRoute.test.ts:6-17`) rather than a bare `Request`,
  because `app/api/readiness/route.ts`'s handler signature itself changed
  from `Request` to `NextRequest` (§4 below) to read the admission
  cookie; every pre-existing assertion in that file is otherwise
  unchanged and still passes (§6).

## 4. Seams and imports this ticket selects (ticket Technical step 1, "each import and seam selected")

New modules (`products/video-call-evaluation-v3/src/sessions/`):

| Module | Responsibility |
|---|---|
| `money.ts` | Non-negative safe-integer USD-cent validation (`validateNonNegativeSafeIntegerCents`). |
| `types.ts` | `SessionPhase`, `ReservationStatus`, `LimitState`, `CapabilityScope`, `MediaSelection`, `CreateSessionRequestPayload`, `SessionSnapshot`, `CapabilityRecord`, `RecoveryAuthorityRecord`, `LifecycleAuditEvent`. |
| `settlementGrace.ts` | The configured settlement-grace source (`loadConfiguredSettlementGraceSeconds`) — see §5's "no operator-stated number" finding. |
| `admission.ts` | `evaluateSessionAdmission` — the sole call site invoking `verifyReadiness` for session admission; `createProductionAdmissionSources`. |
| `credentialAuthority.ts` | The protected derivation-key seam (`DerivationKeyProvider`) and deterministic HMAC-SHA256 capability/recovery-cookie derivation (`createCredentialAuthority`), built on `node:crypto`'s `createHmac`/`createHash`/`randomBytes` (no new dependency — identical sourcing discipline to `src/readiness/signature.ts:1`'s `node:crypto` import). |
| `browserAdmission.ts` | Browser-session admission-subject bootstrap/validation, the `__Host-` cookie name/TTL. |
| `requestValidation.ts` | `validateCreateSessionRequest` — schema-version-first validation of `spec.md:256`'s exact `CreateSessionRequest` shape. |
| `repository.ts` | `InMemorySessionRepository` — the atomic boundary (session creation, capability consumption/transition/successor issuance, recovery reads, revocation). |
| `sessionService.ts` | `createSession`/`recoverSession` orchestration; `createProductionDependencies`. |
| `productionSingletons.ts` | One process-lifetime set of in-memory stores, mirroring `products/video-call-evaluation/src/store.ts`'s established singleton-store pattern (inspected for convention only; not imported — a different product). |

Modified files: `app/api/readiness/route.ts` (admission-subject bootstrap
added; the readiness decision/envelope computation is byte-identical),
`tests/readinessRoute.test.ts` (`buildRequest` now constructs a real
`NextRequest`), `README.md` (this member's section).

New files beyond `src/sessions/*`: `app/api/sessions/route.ts`,
`app/api/sessions/[id]/recovery/route.ts`,
`tests/sessions/{money,credentialAuthority,browserAdmission,admission,
repository,requestValidation,sessionService}.test.ts`,
`tests/sessionsRoute.test.ts`, `tests/sessionsRouteAccepted.test.ts`, this
file.

## 5. Findings: no fabricated facts

- **No operator-stated settlement-grace number exists.** Neither
  `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-04.md`
  nor `spec.md` states a settlement-grace seconds value (unlike
  `src/readiness/verify.ts:12,14,16`'s `FUTURE_ISSUANCE_SKEW_MS`/
  `MAX_ATTESTATION_AGE_MS`/`MAX_CREDENTIAL_LIFETIME_MS`, each of which
  cites an exact MAMBO-69249-02 NFR/FR number). `src/sessions/
  settlementGrace.ts:1-19` records this precisely: it commits a single,
  explicitly-labeled implementation default (30 seconds, chosen
  consistent with `spec.md`'s "Timeout policy" row: relay heartbeat
  <= 15s, session mutation <= 10s) rather than presenting an invented
  number as "operator-stated."
- **No committed production derivation-key secret exists.** This
  ticket's own "Live seams" section states: "Protected derivation-key
  seam stubbed by deterministic tests: Inject a deterministic test key
  through the authority interface" — production key provisioning is out
  of scope for this member. `src/sessions/credentialAuthority.ts:40-46`
  (`createProductionDerivationKeyProvider`) returns `null`/`undefined`
  from both methods, recording this absence the same way
  `src/readiness/liveFacts.ts:36,48` records live-provider-facts absence
  (`docs/mambo-69249-02-verified-facts.md` §3.1's "record absence
  precisely... never invented" discipline), rather than inventing a
  plausible-looking default secret. Consequence: production capability
  issuance would *additionally* fail closed with
  `derivation_key_unavailable` even in the hypothetical case that
  provider-verification admission ever succeeded in production (it
  cannot yet — §1.2).
- **No pre-existing "browser-session admission/bootstrap boundary" module
  exists anywhere in this repository** (`grep -rn "bootstrap" products/
  docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/` before this commit:
  zero matches). This ticket's Technical step 8 says to bootstrap "only
  through the existing readiness/bootstrap boundary identified in the
  verified-facts report": the only existing, public, unauthenticated
  boundary this product exposes before session creation is
  `GET /api/readiness` itself (`spec.md`'s "Readiness and Capture Flow"
  step 2 precedes "Active Interview Flow" step 1, "Browser creates a
  bounded session"). This report identifies `GET /api/readiness`
  (`app/api/readiness/route.ts`) as that boundary and this commit extends
  it accordingly (§4); no other candidate boundary exists to identify.

## 6. Command evidence

Commands executed from `products/video-call-evaluation-v3/` on
2026-12-15, after every change in this commit:

| Command | Result |
|---|---|
| `npm ci` | Success — 206 packages, 0 vulnerabilities (unchanged from MAMBO-69249-02: `package.json`/`package-lock.json` are byte-identical to this commit's parent). |
| `npm test` (`node scripts/run-formal-model.mjs && vitest run`) | Success — formal-model runner unchanged (`reachableStateCount: 2049`, `uncoveredDeclaredActions: []`, `invariantHolds: true`, exit 0); **18 Vitest test files, 214 tests, all passing** (was 9 files / 108 tests before this commit; +9 new files / +106 new tests, all under `tests/sessions/` and the two new route-level files). |
| `npm run lint` (`tsc --noEmit`) | Success — no type errors across the whole product, including every new file. |
| `npm run build` (`next build`) | Success — route summary now additionally lists `ƒ /api/sessions` and `ƒ /api/sessions/[id]/recovery` alongside the unchanged `○ /`, `○ /_not-found`, `ƒ /api/readiness`. |

No new runtime dependency: confirmed by `git status --short
package.json package-lock.json` reporting no changes to either file.

## 7. Scope boundary (what this increment does not implement)

Per this ticket's own framing ("the first runnable server-authoritative
session lifecycle increment") and its "Blocks: MAMBO-69249-04-02,
MAMBO-69249-04-03": this commit implements session admission, exact
reservation creation, initial `active_control` capability issuance, and
non-consuming recovery only. It does **not** implement `POST /api/sessions/
{id}/end`, `/relay-token`, `/evaluation`, `/evaluation/retry`, `/report`,
server-side rate limits, the `RehearsalSessionLifecycle` TLA+ model
deliverable, or cutoff/warning/settlement state transitions — all
explicitly named only in the parent `MAMBO-69249-04.md` (not in this
decomposed ticket's own Technical/Acceptance/Validation sections) and
deferred to the blocked follow-on increments. The atomic
`consumeCapability`/successor-issuance primitive those later routes will
call is implemented and directly unit-tested at the repository layer now
(`src/sessions/repository.ts:194-258`,
`tests/sessions/repository.test.ts`'s `consumeCapability`/lost-
acknowledgement suites) per this ticket's own repository responsibilities
("capability-head validation, consumption, transition, and successor
persistence") and Validation requirements ("sequential replay and
concurrent submissions of the same lifecycle capability allow only one
atomic consumption/transition"; "lost acknowledgement... a committed
successor is recoverable"), even though no HTTP route in this increment
calls it yet.
