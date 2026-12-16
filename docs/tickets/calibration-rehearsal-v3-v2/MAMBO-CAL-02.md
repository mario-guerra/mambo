# MAMBO-CAL-02: Privacy-first bounded authoritative interview session

**Status:** PROPOSED
**Dependencies:** MAMBO-CAL-01
**Spec basis:** Rehearsal v3 Architecture Specification; MAMBO-69249-03, -04, -05, and participant setup/interview/failure/recovery scope from -07; Rehearsal v3 epic; Operator Rulings #1 and #2; ADR-0015 and Execution-v2 specification §§3, 4, 7, 11.
**Permitted new dependencies:** No new runtime dependencies beyond browser platform APIs and packages established by CAL-01, except a WebSocket/protocol dependency only when required by the supported provider transport recorded in `docs/verified-facts.md`; deterministic clock/test utilities are permitted. Development-only `@playwright/test` and its managed browser binaries are permitted by Operator Ruling #1. No other new dependency is permitted.
**Commit subject:** `MAMBO-CAL-02: deliver privacy-first bounded interview session`
**Budget:** $75 initial session sub-envelope; $140 non-negotiable hard cost bound per merged feature; proposed $420 program envelope (`3 × $140`) pending operator ratification. Standing auto-grant may raise this session only within both its $140 bound and the remaining $420 program envelope; at either ceiling checkpoint and park with work preserved.

## Why

Deliver the complete live interview behavior in one coherent session: disclosure, guarded asynchronous browser acquisition, authenticated invalidation, authoritative creation and limits, atomic capabilities, acknowledgement recovery, server-owned provider relay, trusted usage and settlement, cutoff-safe ending, and truthful participant setup/interview/failure/recovery views. Browser media, session status, relay authorization, and UI now share one owner, eliminating CAL-01's former dependency on future session authority and the obsolete bidirectional seam.

## Required change

Consume CAL-01's canonical readiness decision without weakening it. Implement disclosure UI and a browser media controller with independent microphone, camera, and screen states. Disclose microphone, camera, screen-share, provider destination, application retention windows, and separately identified provider data-control posture before capture controls are enabled. Require explicit `capturePermitted === true` and genuine participant action before invoking media APIs. Visual frames are transient and eligible only for active, selected, authorized camera or screen sources; do not persist them in browser storage.

Own authenticated invalidation/status in the same session as media. Bind decisions to an authenticated current-session identity resolved through the session service and its in-memory repository, which is the ratified production authority under Operator Ruling #2. Do not add a separate session store or external durability requirement. Stop tracks on source end, explicit stop, verification invalidation, cutoff, authorization loss, and navigation cleanup. Reconcile authoritative snapshots within a maximum 15-second heartbeat, and stop all active tracks before additional relay input.

Close the asynchronous `getUserMedia`/`getDisplayMedia` authorization-generation race. Capture the current authorization generation before starting async acquisition. After the promise resolves, atomically revalidate that the generation is still current and that readiness, session authorization, source selection, and lifecycle state still permit capture. If any check changed while acquisition was in flight, immediately stop every returned track; no stale track may become active, render as active, be sampled, or become relay-eligible. Deterministic delayed-resolution tests must invalidate each authority class while acquisition is pending and prove stale returned tracks are stopped and never exposed as active or relay input.

Commit the Browser Media formal model, checker configuration, and tests for acquisition, denial, source changes, disclosure correctness, visual-send authorization, invalidation, and the in-flight generation race. Add the Operator Ruling #1 Playwright production capture check with genuine enabled user activation and synthetic activation rejection.

Implement schema-versioned session creation, relay-token authorization, end, recovery, evaluation authorization/retry state, report authorization, reservation state, capability hashing/successors, scoped recovery cookies, cutoff-safe end, server-side rate limits, and authoritative snapshots. Use integer USD cents; keep admission reservations separate from accrued trusted and attributable in-flight spend. Warning begins from elapsed duration or accrued/in-flight spend, never reservation alone.

Every accepted lifecycle mutation atomically consumes its submitted capability and issues a successor; persist only hashes. Recovery is read-only, non-consuming, session-bound, and authenticated by its own Secure, HttpOnly, SameSite cookie, never a consumed producer capability. Missing or malformed provider usage leaves the reservation unsettled and blocks evaluation authorization.

Implement a server-only production OpenAI Realtime adapter and an explicit non-production deterministic adapter. Relay only active-session audio and eligible bounded sampled visual frames; never expose reusable provider authorization to the browser. Keep media buffers transient. Normalize only server-observed supported usage into modality-specific tariff-versioned ledger entries, rounding every entry upward to integer cents. Stop relay authorization on end, cutoff, revocation, expiry, connection failure, source loss, or authorization loss. Unsupported modalities remain disabled according to CAL-01 verified facts.

Commit the `RehearsalSessionLifecycle` model, checker configuration, action coverage, and deterministic tests. In both `AuthorizeEvaluation` and `Complete`, parenthesize the complete `IF/THEN/ELSE` expression before following `/\` conjuncts. Bound retry looping with a finite counter, retain failure/retry, explain fairness, and machine-check the nominal accepted-end → settling → settled/released → evaluation-authorized → completed-report reachability path while exercising stuck reservation and lost acknowledgement paths.

Compose participant setup, active interview, safe-end, recovery, and evaluation-retry states from authoritative API snapshots and browser source events. Render independent selection/source states, duration/spend warning/cutoff, explicit failures, and safe recovery. Never resend a consumed capability or label unavailable context as live. Report presentation is owned by CAL-03 with the evidence/report producer to avoid a reverse dependency.

## Deliverable paths

- products/video-call-evaluation-v3/

## Seams

### Provides
- settled-session-evidence-boundary: owns authenticated session identity and status, browser source lifecycle and authorization-generation state, disclosure, authoritative snapshots, capability-chain and recovery behavior, relay/source event metadata, trusted usage and tariff ledger data, settlement/release and evaluation-authorization state, and session-scoped evidence handoff without raw media

### Consumes
- verified-readiness-boundary: consumes canonical ReadinessStatus, schema version, provider support and binding facts, server-time freshness, capturePermitted polarity, reasons, timestamps, revocation behavior, and remaining-duration feasibility without reinterpreting readiness

## Bar intents

- A participant sees microphone, camera, screen-share, provider destination, application-retention, and separate provider-data-control disclosures before any capture control can create a browser track.
- No microphone, camera, or screen API is invoked without fresh `capturePermitted === true` and genuine participant activation; a real browser rejects synthetic activation.
- If readiness, authenticated session authorization, source selection, or lifecycle generation changes while media acquisition is pending, every stale returned track is stopped and never becomes active, visible as active, sampled, or relay-eligible.
- Microphone, camera, and screen status remain independent and truthful, and authenticated invalidation or bounded snapshot reconciliation stops active tracks before any further relay input.
- A freshly verified participant can create a bounded session that reserves exactly its declared integer-cent maximum and exposes truthful duration/spend limits and a scoped recovery authority.
- Every accepted lifecycle mutation consumes one current capability atomically, issues its successor, and a lost acknowledgement is recovered read-only without replaying the consumed producer capability.
- The production relay alone holds provider authority, accepts only currently authorized audio/visual input, keeps raw buffers transient, and cannot silently select the test adapter in production.
- Server-observed usage becomes supported modality-specific tariff entries rounded upward per entry; missing or malformed usage leaves the session unsettled and evaluation unauthorized.
- End, cutoff, revocation, expiry, source loss, connection failure, or authorization loss stops media and provider use and reaches a truthful safe-end/settlement or blocked state.
- The participant sees authoritative setup, active interview, source, warning, cutoff, failure, recovery, and retry states and never sees unavailable context represented as live.
- Browser-media and lifecycle formal checks exercise invalid, failure, race, stuck-reservation, lost-acknowledgement, finite-retry, and nominal completion actions with declared coverage.

## Acceptance criteria

- [ ] **CAL02-AC01** (`MAMBO-69249-03` AC1): The setup UI discloses microphone, camera, screen-share, provider destination, application retention windows, and separately identified provider data-control posture before capture controls are enabled.
- [ ] **CAL02-AC02** (`MAMBO-69249-03` AC2): `getUserMedia` and `getDisplayMedia` are not called when readiness is blocked, stale, unsupported, revoked, or otherwise lacks `capturePermitted === true`.
- [ ] **CAL02-AC03** (`MAMBO-69249-03` AC3): Microphone, camera, and screen states render independently as not requested, requesting, active, denied, ended, unavailable, or blocked.
- [ ] **CAL02-AC04** (`MAMBO-69249-03` AC4): Verification invalidation and authoritative snapshot reconciliation stop all active tracks before additional relay input is sent.
- [ ] **CAL02-AC05** (`MAMBO-69249-03` AC5): Visual frames are eligible only for active, selected, authorized camera or screen sources and are not persisted in browser storage.
- [ ] **CAL02-AC06** (`MAMBO-69249-03` AC6): Formal-model and deterministic tests cover all declared media actions, blocked acquisition, source termination, disclosure consistency, and authorized visual transmission.
- [ ] **CAL02-AC07** (`MAMBO-69249-03` AC7): A Playwright real-browser integration check mounts the production capture setup, performs a genuine enabled user action on a capture control, and verifies production browser-adapter invocation and the trusted-event boundary (synthetic activation rejected).
- [ ] **CAL02-AC08** (`MAMBO-69249-04` AC1): Session creation requires fresh verification, reserves exactly declared maximum cents, returns visible limits, and issues a Secure, HttpOnly, SameSite session-bound recovery cookie.
- [ ] **CAL02-AC09** (`MAMBO-69249-04` AC2): Every accepted state-changing lifecycle action atomically consumes its submitted capability and issues a successor; only hashes are persisted server-side.
- [ ] **CAL02-AC10** (`MAMBO-69249-04` AC3): Recovery is read-only, non-consuming, session-bound, rejects expired/revoked/cross-session cookies, and returns the authoritative current capability-chain head.
- [ ] **CAL02-AC11** (`MAMBO-69249-04` AC4): End and cutoff stop authorization, transition through ending/settling, and block evaluation until settlement or explicit release.
- [ ] **CAL02-AC12** (`MAMBO-69249-04` AC5): Warning derives from elapsed duration or accrued trusted/in-flight attributable spend, never reservation alone; cutoff prevents further provider authorization.
- [ ] **CAL02-AC13** (`MAMBO-69249-04` AC6): The formal model contains parenthesized `IF/THEN/ELSE` assignments in both `AuthorizeEvaluation` and `Complete`.
- [ ] **CAL02-AC14** (`MAMBO-69249-04` AC7): The formal model bounds retry looping, retains an evaluation-failure and retry path, proves nominal completion reachability under declared fairness, and has coverage requiring every nominal-path action to fire.
- [ ] **CAL02-AC15** (`MAMBO-69249-04` AC8): Deterministic tests cover consumed-capability rejection, lost acknowledgement recovery, concurrent recovery, recovery expiry, stuck reservation, cutoff safe-end, evaluation authorization, and retry.
- [ ] **CAL02-AC16** (`MAMBO-69249-05` AC1): Browser-facing code receives no OpenAI API key, provider session secret, or reusable provider authorization.
- [ ] **CAL02-AC17** (`MAMBO-69249-05` AC2): The production adapter accepts only server-authorized active-session audio and eligible visual-frame envelopes.
- [ ] **CAL02-AC18** (`MAMBO-69249-05` AC3): Camera and screen context use bounded sampled frames and omit disabled, ended, unavailable, expired, unauthorized, or unsent sources.
- [ ] **CAL02-AC19** (`MAMBO-69249-05` AC4): Relay buffers are transient, cleared after send/discard, and no raw media/frame payload is persisted or emitted in structured logs.
- [ ] **CAL02-AC20** (`MAMBO-69249-05` AC5): Provider usage is accepted only from the server-owned adapter and is normalized into separately rounded, tariff-versioned modality ledger entries.
- [ ] **CAL02-AC21** (`MAMBO-69249-05` AC6): Missing or malformed usage produces an unsettled state that blocks evaluation through the Session Authority contract.
- [ ] **CAL02-AC22** (`MAMBO-69249-05` AC7): Tests exercise production-adapter request construction with mocked transport and prove the explicit test adapter is not selected for production configuration.
- [ ] **CAL02-AC23** (`MAMBO-69249-07` AC1): The participant can select topic, optional preset, camera, and screen independently while microphone requirements are clearly shown.
- [ ] **CAL02-AC24** (`MAMBO-69249-07` AC2): Active interview UI renders authoritative elapsed duration, declared duration bound, spend/limit state, source states, and end action.
- [ ] **CAL02-AC25** (`MAMBO-69249-07` AC3): Permission, connection, verification, cutoff, settlement, and evaluation failures render explicit truthful states and available safe recovery actions.
- [ ] **CAL02-AC26** (`MAMBO-69249-07` AC4): The UI never labels unavailable microphone, camera, screen, or provider input as active/live context.
- [ ] **CAL02-AC27** (`MAMBO-69249-07` AC5): Recovery uses the recovery endpoint after ambiguous acknowledgement and does not resend a consumed producer capability.
- [ ] **CAL02-AC28** (`MAMBO-69249-07` AC7): Component and integration tests verify authoritative snapshot rendering and participant-visible failure polarity.

## Invariants

This feature owns and must prove:

- **INV-3:** unavailable, ended, blocked, stale, or unauthorized media/provider input is never presented as active or live, including tracks returned from a stale acquisition generation.
- **INV-4:** provider authorization and usage cease after end, cutoff, revocation, expiry, or other termination; secrets and raw media remain outside browser-visible authority, persistence, and logs.
- **INV-5:** evaluation authorization requires authoritative settlement or release and a valid current successor capability; unsettled sessions fail closed.
- **INV-6:** under declared fairness, the accepted nominal end path reaches trusted settlement/release, evaluation authorization, and a completed report state; every path action fires in model coverage.
- **INV-7:** acknowledgement recovery is separate from consumed producer capabilities and returns the authoritative current chain head without mutation.
- **INV-10:** participant disclosure and rendered source state match actual capture state before, during, and after asynchronous acquisition.
- **INV-12:** visual transmission requires a current authorization generation and a fresh, active, selected, authorized camera or screen source.

CAL-02 consumes and enforces producer-owned INV-2 at every acquisition, revalidation, session-creation, and relay-continuation boundary; it does not redefine provider readiness.

## Out of scope

Evidence/report content validation, fairness policy, report presentation, retention jobs, external telemetry vendors, live provider execution, credentials, durable external session storage, and report export/copy are out of scope.

## Rollback and park conditions

Fail closed and park with work preserved on a stale acquisition generation, unverified transport/usage semantics, malformed or missing usage, inability to settle safely, capability-chain contradiction, unreachable nominal completion, required `.lockedfiles` edit, unpermitted dependency, seam change, loop exhaustion, the $140 per-feature bound, or exhaustion of the remaining ratified program envelope. Never expose stale returned tracks, estimate unsupported usage, replace the production adapter with the test adapter, simulate success, replay a consumed capability, or invent client lifecycle state.

## Validation

Before merge, run the repository verification profile plus product `npm run build`, `npm test`, and `npm run lint`; committed browser-media and lifecycle model checker/action-coverage commands; deterministic disclosure/acquisition/invalidation tests; delayed-resolution authorization-generation race tests for readiness, session authorization, source selection, and lifecycle invalidation; the Playwright genuine/synthetic activation check; and deterministic production-adapter, tariff, settlement, capability/recovery, and participant-flow tests. Runtime transport is mocked and credentials are absent. Live provider/project validation remains post-merge operator work and is never a merge prerequisite.

## Locked-surface rule

Never create, modify, or delete a `.lockedfiles` match. This ticket may change only `products/video-call-evaluation-v3/`; it must not touch `config/test-commands.v2.toml`, old products, old tickets/specs, or report evidence paths. Browser media, authenticated status, session authority, relay, and interview UI must land together in this session. If implementation appears to require any other path, frozen contract/ADR/policy edit, or dependency not expressly permitted above, stop and escalate before work starts.