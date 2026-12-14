# Rehearsal v3 — fail-closed product foundation

This is the first increment of Rehearsal v3, the factory's third attempt
at an AI interview-rehearsal web application (see
`docs/epics/MAMBO-E-02-rehearsal-v3.md`). It ships **no interview
functionality**: it is the independently installable Next.js, React,
TypeScript, Tailwind, and Vitest product foundation, a canonical
fail-closed readiness contract, and the deterministic command surface
that every later Rehearsal v3 member builds on.

## What this member ships

- A versioned readiness domain (`src/readiness/`) exporting the
  architecture's `VerificationReason`, `ReadinessStatus`, and
  `ApiResponse<T>` types plus two stateless factories:
  `blockedReadiness` (the canonical fail-closed decision) and
  `readinessEnvelope` (the schema-versioned API wrapper).
- `GET /api/readiness` (`app/api/readiness/route.ts`): a thin adapter
  over `readinessEnvelope` that makes no provider, credential,
  persistence, media, or network call.
- The participant-facing root page (`app/page.tsx`): renders the same
  canonical blocked decision and `missing_attestation` reason in
  participant-readable text. It has no media permission, capture
  control, session control, provider branding, or authentication
  control — those are explicitly out of scope until a later member
  implements real provider attestation.

See `docs/verified-facts.md` for the repository-fact inspection,
dependency-audit result, and capability classification this member's
implementation rests on.

## Commands

```bash
npm ci
npm audit --audit-level=high
npm test
npm run lint
npm run build
```

All five commands must succeed with no provider credential, remote
asset, browser media access, or live service call. `npm run dev` /
`npm run start` run the real Next.js dev/production servers locally.
