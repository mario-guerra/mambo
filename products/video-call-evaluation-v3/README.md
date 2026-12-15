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

## Commands

```bash
npm ci
npm audit --audit-level=high
npm test
npm run lint
npm run build
```

All five commands must succeed with no provider credential, remote
asset, browser media access, or live service call. `npm test` also runs
the formal provider-gate model runner (`scripts/run-formal-model.mjs`)
before `vitest`: a pure, local, offline computation with no credential
or network access. `npm run dev` / `npm run start` run the real Next.js
dev/production servers locally.
