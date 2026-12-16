# MAMBO-CAL-01: Runnable fail-closed provider readiness foundation

**Status:** PROPOSED
**Dependencies:** none
**Spec basis:** Rehearsal v3 Architecture Specification; MAMBO-69249-01 and -02; Rehearsal v3 epic; ADR-0015 and Execution-v2 specification §§3, 4, 7, 11.
**Permitted new dependencies:** Next.js, React, TypeScript, Tailwind, Vitest, and only their necessary type/build packages; a development-only formal-model runner wrapper if it executes from committed tooling without credentials. No other new dependency is permitted.
**Commit subject:** `MAMBO-CAL-01: deliver runnable fail-closed provider readiness`
**Budget:** $75 initial session sub-envelope; $140 non-negotiable hard cost bound per merged feature; proposed $420 program envelope (`3 × $140`) pending operator ratification. Standing auto-grant may raise this session only within both its $140 bound and the remaining $420 program envelope; at either ceiling checkpoint and park with work preserved.

## Why

Deliver one runnable product increment in which current provider and repository facts are recorded and server-authoritative readiness fails closed. This session owns the complete foundation and provider-verification decision without consuming browser media, authenticated session status, or any authority that CAL-02 has not built.

## Required change

Create the greenfield Next.js, TypeScript, Tailwind, and Vitest application under `products/video-call-evaluation-v3/`, with a participant-facing readiness experience, common schema-versioned API envelopes, deterministic build/test/lint entrypoints, and the sole factory registration in `config/test-commands.v2.toml`. Tests must execute actual routes, components, and domain behavior, not file-presence or placeholder behavior.

Inspect repository-local configuration and current provider documentation available to the implementation environment. Commit `products/video-call-evaluation-v3/docs/verified-facts.md` with citations, access dates, supported and unsupported claims, selected transport/model/usage/privacy facts, and the discovered test-command format. Unsupported or unverifiable provider capabilities remain disabled. A conflict with the ratified privacy, capture, relay, or lifecycle contract escalates; it must not be weakened.

Implement typed provider attestation, deployed configuration, revocation, contract-manifest, signature-verification adapter, and canonical `GET /api/readiness` using versioned response envelopes. Validate signatures, organization/project/model/contract/privacy bindings, future skew, maximum age, expiry, revocation, supported contract, and remaining freshness for selected duration plus settlement grace. Use server time. Runtime live behavior remains disabled unless committed facts support it.

Commit the Provider Gate formal model, checker configuration, deterministic runner, and tests covering every declared gate action and failure reason. Formal state spaces must include invalid and failure inputs; capture permission may be true only when every freshness predicate holds. The runner and action coverage execute through the product test suite.

## Deliverable paths

- products/video-call-evaluation-v3/
- config/test-commands.v2.toml

## Seams

### Provides
- verified-readiness-boundary: owns canonical ReadinessStatus data, schema version, provider support and binding facts, server-time freshness, capturePermitted polarity, reason codes, timestamps, revocation behavior, and remaining-duration feasibility; it provides no media tracks or session authority

### Consumes
- none: this foundation has no incoming cross-feature seam

## Bar intents

- The greenfield product runs its registered build, test, and lint entrypoints and renders a participant-facing readiness experience rather than a placeholder.
- Current repository and provider facts are cited with access dates, and every unsupported or unverifiable live capability remains visibly disabled.
- The readiness route returns one canonical schema-versioned server-time decision with support, freshness, capture permission, reasons, and timestamps.
- Every declared invalid signature, age, expiry, revocation, future issue, binding, privacy, contract-support, or remaining-freshness condition fails closed.
- Capture permission is possible only when expiry covers selected duration plus settlement grace, and client input cannot control current time.
- Formal checks and deterministic tests exercise every declared provider-gate action, including invalid and failure inputs, and are invoked by the product test suite.

## Acceptance criteria

- [ ] **CAL01-AC01** (`MAMBO-69249-01` AC1): `products/video-call-evaluation-v3/package.json` defines `build`, `test`, and `lint` scripts.
- [ ] **CAL01-AC02** (`MAMBO-69249-01` AC2): Running `npm run build`, `npm test`, and `npm run lint` from `products/video-call-evaluation-v3/` exits successfully.
- [ ] **CAL01-AC03** (`MAMBO-69249-01` AC3): The application renders a participant-facing readiness/disclosure page rather than a placeholder-only shell.
- [ ] **CAL01-AC04** (`MAMBO-69249-01` AC4): Vitest tests execute application route, component, or domain behavior rather than only asserting file existence.
- [ ] **CAL01-AC05** (`MAMBO-69249-01` AC5): `config/test-commands.v2.toml` registers the v3 build, test, and lint commands in its repository-defined format.
- [ ] **CAL01-AC06** (`MAMBO-69249-01` AC6): `products/video-call-evaluation-v3/docs/verified-facts.md` records cited provider and repository facts, access dates, unsupported conditions, and disabled-capability posture.
- [ ] **CAL01-AC07** (`MAMBO-69249-01` AC7): No files under `products/video-call-evaluation/` or `products/video-call-evaluation-v2/` are modified.
- [ ] **CAL01-AC08** (`MAMBO-69249-02` AC1): `GET /api/readiness` returns a schema-versioned canonical `ReadinessStatus` with `supported`, `fresh`, `capturePermitted`, reason codes, and timestamps.
- [ ] **CAL01-AC09** (`MAMBO-69249-02` AC2): Invalid signature, stale, expired, revoked, future-issued, binding-mismatched, privacy-mismatched, unsupported-contract, and insufficient-remaining-freshness attestations fail closed.
- [ ] **CAL01-AC10** (`MAMBO-69249-02` AC3): A valid decision permits capture only when expiry covers selected duration plus settlement grace.
- [ ] **CAL01-AC11** (`MAMBO-69249-02` AC4): Tests prove server time, rather than client input, governs freshness.
- [ ] **CAL01-AC12** (`MAMBO-69249-02` AC5): The committed formal model checks capture permission only when all freshness predicates hold and includes invalid/failure actions.
- [ ] **CAL01-AC13** (`MAMBO-69249-02` AC6): The formal-model runner and deterministic tests are invoked by the product test suite.

## Invariants

This feature owns and must prove:

- **INV-1:** deterministic build, test, and lint verification is armed from the first runnable increment and remains the merge basis for later sessions.
- **INV-2:** capture permission requires every fresh provider-verification predicate; invalid and failure inputs are reachable and rejected.

CAL-01 provides only the readiness decision. It does not own or consume browser acquisition, authenticated invalidation/status, session lifecycle state, or relay eligibility.

## Out of scope

Browser permission prompts, media acquisition/disclosure controllers, authenticated session invalidation/status, session creation or mutation, reservations, provider WebSocket transport, trusted usage settlement, participant interview/recovery UI, evaluation/report generation, completed live provider validation, credentials, signing keys, and operator evidence are out of scope.

## Rollback and park conditions

Park with work preserved on a ratified-contract conflict, any required `.lockedfiles` edit, any dependency outside the permitted list, inability to keep an unsupported provider capability disabled, an unratified seam change, loop exhaustion, the $140 per-feature bound, or exhaustion of the remaining ratified program envelope. Fail closed rather than substitute client time, unsupported provider claims, or documentation for runtime readiness behavior.

## Validation

Before merge, run the repository verification profile plus, from `products/video-call-evaluation-v3/`, `npm run build`, `npm test`, `npm run lint`, and the committed provider-gate formal-model/action-coverage commands. Validate registered factory commands against the same product entrypoints. These are offline deterministic merge checks; live provider/project validation is post-merge operator work and is never a merge prerequisite.

## Locked-surface rule

Never create, modify, or delete a `.lockedfiles` match. This ticket may change only its ratified deliverable paths; `config/test-commands.v2.toml` is the only factory-side change in the entire calibration program. It must not implement browser media or session authority. If implementation appears to require any other path, frozen contract/ADR/policy edit, or new dependency, stop and escalate before work starts.