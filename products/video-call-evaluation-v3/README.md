# Rehearsal v3 — fail-closed product foundation

This is the first increment of Rehearsal v3, the factory's third attempt
at an AI interview-rehearsal web application (see
`docs/epics/MAMBO-E-02-rehearsal-v3.md`). It ships **no interview
functionality**: it is the independently installable Next.js, React,
TypeScript, Tailwind, and Vitest product foundation, a canonical
fail-closed readiness contract, and the deterministic command surface
that every later Rehearsal v3 member builds on.

## What this member ships (MAMBO-69249-01)

- A versioned readiness domain (`src/readiness/`) exporting the
  architecture's `VerificationReason`, `ReadinessStatus`, and
  `ApiResponse<T>` types plus two stateless factories:
  `blockedReadiness` (the canonical fail-closed decision) and
  `readinessEnvelope` (the schema-versioned API wrapper).
- `GET /api/readiness` (`app/api/readiness/route.ts`): a thin adapter
  over `readinessEnvelope` that makes no provider, credential,
  persistence, media, or network call.
- The participant-facing root page (`app/page.tsx`): renders the same
  canonical blocked decision in participant-readable text. It has no
  media permission, capture control, session control, provider
  branding, or authentication control.

## Provider verification gate (MAMBO-69249-02)

- The full provider-verification domain (`src/readiness/*.ts`): typed
  `ProviderAttestation`/`DeployedProviderConfig`/`ProviderContractManifest`
  contracts, strict RFC 3339 timestamp parsing (`timestamp.ts`), RFC 8785
  JCS canonicalization (`jcs.ts`), strict unpadded base64url encoding
  (`base64url.ts`), an Ed25519 signature-verification adapter
  (`signature.ts`, built on `node:crypto`, no new dependency), capture-
  policy validation (`capturePolicy.ts`), and the always-absent runtime
  sources (`liveFacts.ts`) that keep this product fail-closed until a
  later member commits live deployment authority.
- The sole canonical decision function, `verifyReadiness` (`verify.ts`):
  the only code in this product that computes `supported`, `fresh`,
  `capturePermitted`, and `state`. The route, UI, and tests consume its
  output as-is.
- A committed finite provider-gate model and deterministic runner
  (`src/formal/providerGateModel.mjs`, `scripts/run-formal-model.mjs`):
  mirrors the architecture's committed `RehearsalProviderGate` TLA+
  module (`docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md`)
  as a small boolean-flag finite-state model, checks the
  `CaptureRequiresFreshVerification` invariant across every reachable
  state, and accounts for zero-coverage declared gate actions. Wired
  into `npm test` ahead of `vitest run`.
- Every default/production source in this member (`loadLiveProviderFacts`,
  `loadRuntimeAttestation`, `loadServerCapturePolicy`) returns an absent
  value: no committed repository authority establishes a supported live
  provider deployment, so `GET /api/readiness` and `/` always report
  `live_provider_facts_absent`, regardless of query parameters, headers,
  cookies, or request body content.

See `docs/mambo-69249-02-verified-facts.md` (and `docs/verified-facts.md`
for the prior member) for the repository-fact inspection, dependency-
audit result, and capability classification this member's implementation
rests on.

## Session admission, capability, and recovery authority (MAMBO-69249-04-01)

- A new server-side session domain (`src/sessions/*.ts`): schema-versioned
  `CreateSessionRequest` validation (`requestValidation.ts`), non-negative
  safe-integer USD-cent validation (`money.ts`), the full `SessionPhase`/
  `ReservationStatus`/`LimitState`/`SessionSnapshot`/`CapabilityScope`/
  `CapabilityRecord`/`RecoveryAuthorityRecord`/`LifecycleAuditEvent` domain
  types (`types.ts`), server-side session admission that derives its
  decision only through MAMBO-69249-02's `verifyReadiness`
  (`admission.ts`), a protected versioned derivation-key seam and
  deterministic HMAC-based capability/recovery-cookie derivation
  (`credentialAuthority.ts`), an atomic in-memory repository
  (`repository.ts`) that is the sole boundary for session creation,
  capability consumption/transition/successor issuance, and non-consuming
  recovery, and a browser-session admission-subject authority
  (`browserAdmission.ts`) bootstrapped only from `GET /api/readiness`.
- `POST /api/sessions` (`app/api/sessions/route.ts`) and
  `GET /api/sessions/{id}/recovery`
  (`app/api/sessions/[id]/recovery/route.ts`): thin adapters over
  `src/sessions/sessionService.ts`, which owns every ordering/
  authorization rule. `GET /api/readiness` additionally bootstraps (mints
  or reuses) the opaque `__Host-`-prefixed browser-session admission
  cookie; the readiness decision itself is unchanged.
- Only capability/recovery-cookie *hashes* and non-secret derivation
  metadata are ever persisted; no committed production derivation-key
  secret exists yet (same documented-absence discipline as
  `loadLiveProviderFacts`/`loadRuntimeAttestation`), so production
  capability issuance — already unreachable today because
  `loadLiveProviderFacts`/`loadRuntimeAttestation` are still always
  absent — would itself additionally fail closed.

See `docs/mambo-69249-04-verified-facts.md` for the repository-fact
inspection, exact seam citations, and command-evidence this member's
implementation rests on.

## Disclosure-first readiness setup (MAMBO-69249-03-01)

- `src/readiness/runtimeContract.ts`: `evaluateRuntimeReadiness`, the
  sole runtime boundary that turns an untyped readiness envelope into a
  trusted `ReadinessStatus` or rejects it. It fails closed for a
  non-object envelope/`data`, a wrong-typed field, an unrecognized
  schema version, an unrecognized reason code, and — independently of
  shape validity — for any payload whose fields are not mutually
  coherent with `verifyReadiness`'s own invariants (a `capturePermitted:
  true` claim is only ever trusted when `state`, `supported`, `fresh`,
  `reasons`, and `expiresAt` are all simultaneously consistent with a
  genuinely ready decision).
- `app/components/CaptureSetup.tsx`: the disclosure-first setup surface,
  added to the existing root page (`app/page.tsx`) alongside the
  unchanged `ReadinessNotice`. Always renders the six required
  disclosures (microphone, camera, screen sharing, provider destination,
  application retention, provider data-control posture) before any
  capture-source control. Mounts the interactive camera/screen
  selection controls only when `evaluateRuntimeReadiness` reports a
  coherently `capturePermitted: true` decision; otherwise renders a
  blocked/unavailable notice and no interactive control at all — the
  strictest reading of "capture controls disabled." Selecting a source
  only records participant intent (`MediaSelection`, `src/sessions/types.ts`)
  for an upcoming session; it never represents a source as active, calls
  `getUserMedia`/`getDisplayMedia`, or writes to any browser storage API.
- No readiness network client, authenticated session-status polling, or
  relay-input boundary is introduced by this member: it continues
  consuming `readinessEnvelope()` the same way `app/page.tsx` already
  did, and only inspects (does not call) the MAMBO-69249-04-01
  authenticated recovery contract (`GET /api/sessions/{id}/recovery`)
  that a later member will bind session-status reconciliation to.

See `docs/mambo-69249-03-verified-facts.md` for the repository-fact
inspection, exact seam citations, and command-evidence this member's
implementation rests on.

## Production media acquisition and the trusted-interaction boundary (MAMBO-69249-03-02)

- Typed media-source/source-state contracts (`src/media/types.ts`):
  `MediaSourceKind` (`"microphone" | "camera" | "screen"`) and the full
  independent per-source `SourceState` domain (`not_requested`,
  `requesting`, `active`, `denied`, `ended`, `unavailable`, `blocked`).
- `src/media/browserMediaAdapter.ts`: the sole production
  `BrowserMediaAdapter`, requesting exactly the platform media each
  source needs (`getUserMedia({audio:true,video:false})` for
  microphone, `getUserMedia({audio:false,video:true})` for camera,
  `getDisplayMedia({video:true})` for screen) and stopping every track
  of a stream idempotently.
- `src/media/acquisitionErrorClassification.ts`: verified
  `DOMException`-name classification (MDN-cited) into exactly one of
  `denied` / `unavailable` / `abort` / `unknown`.
- `src/media/mediaCaptureController.ts`: the guarded, independent
  per-source state machine. Requires a selected source and
  `capturePermitted === true` before ever calling the adapter; maps
  `denied → "denied"`, `unavailable → "unavailable"`,
  `abort → "not_requested"` (unless a concurrent terminal transition —
  an explicit stop — has already superseded it, in which case the
  stale resolution is dropped entirely), and `unknown → "blocked"`.
- `src/media/productionMediaCaptureController.ts`: the one production
  wiring point (`createMediaCaptureController(createBrowserMediaAdapter())`);
  no other product module imports `createBrowserMediaAdapter`
  (`tests/media/adapterSoleCaller.test.ts` statically sweeps the
  committed source tree to enforce this).
- `app/components/CaptureSetup.tsx`'s `SourceSelectionControls` now
  additionally renders one independent, accessible (`role="status"`,
  `aria-live="polite"`) state label plus a request-access button per
  source. Each button's click handler is the trusted-interaction
  boundary: it inspects `event.nativeEvent.isTrusted` — the real,
  original browser event, never a caller-supplied boolean — and returns
  before calling the controller (and therefore before any adapter or
  platform-media call) unless that native event is genuinely trusted.
  No alternate, trust-bypassing capture entry point exists anywhere in
  this product.
- `app/page.tsx`'s `playwrightOnlyPermittedOverride()`: the real
  participant-facing production setup route still calls
  `readinessEnvelope()` unconditionally in every real deployment (no
  part of the fail-closed verification pipeline is touched); only when
  a dedicated, non-request-derived server-process variable
  (`REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS=1`, set only by
  `playwright.config.ts`'s `webServer`) is present does this route
  substitute a repository-controlled-response `capturePermitted: true`
  fixture at this one presentation boundary, needed because this
  product's real provider-verification pipeline is, by design, always
  fail-closed (see that function's docstring for the full rationale).
- `tests/browser/captureControl.spec.ts` (`playwright.config.ts`, `npm
  run test:browser`): a real-Chromium integration check (operator
  Ruling #1, `docs/operations/operator-rulings.md`) that mounts the
  real production setup route (`/`), stubs
  `navigator.mediaDevices.getUserMedia`/`getDisplayMedia` beneath the
  real, unmodified production adapter, then proves a genuine trusted
  `page.click()` reaches that stubbed platform boundary (and the
  resulting source state is presented as `active`) while an untrusted,
  script-dispatched synthetic click never does. Runs against this
  product's real, committed production build (`next build` then `next
  start`), not the development server. `@playwright/test` is a
  development-only dependency (operator amendment, Ruling #1).

See `docs/mambo-69249-03-02-verified-facts.md` for the repository-fact
inspection, exact seam citations, and command-evidence this member's
implementation rests on.

## Commands

```bash
npm ci
npm audit --audit-level=high
npm test
npm run lint
npm run build
npm run test:browser
```

All six commands must succeed with no provider credential, remote
asset, uncontrolled browser media access, or live service call. `npm
test` also runs the formal provider-gate model runner
(`scripts/run-formal-model.mjs`) before `vitest`: a pure, local, offline
computation with no credential or network access. `npm run
test:browser` runs this product's real production build in a real,
local, headless Chromium browser (`@playwright/test`, pinned to match
this environment's prebuilt browser binary); every platform media call
it exercises is stubbed at `navigator.mediaDevices` by the test itself,
so it never requests a real microphone/camera/screen or talks to any
live service either. `npm run dev` / `npm run start` run the real
Next.js dev/production servers locally.
