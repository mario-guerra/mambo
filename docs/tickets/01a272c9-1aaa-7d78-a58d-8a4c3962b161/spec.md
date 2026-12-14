# Rehearsal v3 Architecture Specification

## Executive Summary

**Purpose.** Define the component architecture for Rehearsal v3, a working AI interview-rehearsal web application with an audio-only AI interviewer, optional camera and screen-share context, bounded realtime spend, evidence-grounded evaluation, and provider verification before any media capture.

**Scope — in.** The greenfield product at `products/video-call-evaluation-v3/`, including its Next.js application, server-controlled realtime relay, provider-verification gate, session lifecycle, evidence/evaluation pipeline, formal models, deterministic test harness, and committed live-validation tooling. The required factory-side registration change at `config/test-commands.v2.toml` is also in scope and is owned by the Foundation and Deterministic Verification component.

**Scope — out.** Changes to `products/video-call-evaluation/` and `products/video-call-evaluation-v2/`; real provider credentials; operator signing keys; live provider-project configuration; and any claim that post-merge live validation occurred before committed evidence exists.

**Ownership.** The product directory is owned by the Rehearsal v3 delivery program. The Foundation and Deterministic Verification component owns the narrowly scoped required registration at `config/test-commands.v2.toml`. Each build component below has a named owner boundary. The final operational-validation component owns README truthfulness verification and live-validation tooling.

**Status.** Architecture-ready for decomposition, subject to implementation-time verification of current OpenAI Realtime capabilities and the repository’s factory test-command registration format.

**Budget envelope: $150.00 USD**

### Phase-0 Verification Status

Verified from supplied source:

- `docs/epics/MAMBO-E-02-rehearsal-v3.md` confirms the greenfield directory, read-only v1/v2 baselines, mandatory deterministic verification from member 01, commit-only live validation, and the binding lifecycle/provider-verification rulings.
- `.lockedfiles` does not protect `docs/epics/*`, `config/test-commands.v2.toml`, or the new `products/video-call-evaluation-v3/` path. It does protect `contracts/schemas/*`, `docs/policies/*`, `.agent/workflows/*`, and `AGENTS.md`; this design does not require changing those paths.
- No `products/video-call-evaluation-v3/` implementation exists in the supplied repository map. Therefore there are no existing product imports, implementations, or product data flows to preserve.
- The ratified PRD is treated as the normative product contract.

Unmet verification obligations that cannot be discharged from supplied source:

1. Current provider support for the required Realtime audio transport, `input_image` transport, usage-event semantics, selected model, and applicable ZDR/equivalent entitlement.
2. The exact current structure and registration semantics of the factory-side test-command configuration.
3. The deployed provider-project configuration and attestation authority, which are intentionally operator-held and must not be repository merge prerequisites.

The first runnable build component, **Foundation and Deterministic Verification**, must commit `products/video-call-evaluation-v3/docs/verified-facts.md` with source citations and must implement against those findings in the same member. Unsupported provider capabilities must remain disabled. Provider-project verification remains an operator procedure, enforced by a committed runtime gate.

No conflict with a supplied frozen contract was identified. If verified provider documentation or the deployed provider configuration conflicts with the ratified PRD, the implementation must escalate rather than substitute a weaker privacy, relay, capture, or lifecycle contract.

## Requirements

### Functional Requirements

1. The product shall be implemented in `products/video-call-evaluation-v3/` using Next.js, TypeScript, Tailwind, and Vitest, except for the required member-01 factory registration at `config/test-commands.v2.toml`.
2. The product shall expose a participant-facing audio-only AI interviewer while allowing independently optional camera and screen-share context.
3. The browser shall not request microphone, camera, or display-capture permission until server-authoritative provider verification is supported, valid, configuration-bound, fresh, and unrevoked.
4. The application shall use a server-controlled relay for provider interaction and shall not disclose an OpenAI API key, provider session secret, or durable provider authorization to the browser.
5. The application shall enforce visible duration and spend limits before realtime usage begins and shall stop provider usage at a limit or authorization failure.
6. The application shall settle or release realtime reservations using trusted server-observed provider usage before evaluation may run.
7. The authorized lifecycle shall make the nominal path reachable: active interview → accepted end → ended/settling → settled or released → evaluation authorized → completed report.
8. Lost acknowledgements shall be recoverable through a separate, non-consuming, session-bound recovery credential; consumed producer capabilities shall not be used to recover acknowledgements.
9. Evaluation reports shall contain only evidence-linked observations, coaching, limitations, and next actions; they shall not score protected traits or treat absent visual input as negative evidence.
10. Raw microphone audio, camera video, display video, and sampled visual frames shall not persist after transient relay processing. Report availability shall not exceed 24 hours; aggregate usage, reservation, settlement, and audit records shall not exceed 90 days.
11. The final delivery member shall commit live-validation probes, dry-run/mock support, runbook, checklist, evidence schema/template, and deterministic validation without requiring credentials, hardware, or operator participation for merge.
12. Member 01 shall deliver a runnable product increment and register passing `build`, `test`, and `lint` commands for deterministic execution on all subsequent members.

### Non-Functional Requirements

1. `npm run build`, `npm test`, and `npm run lint` shall exit with status 0 from `products/video-call-evaluation-v3/` for every mergeable member after member 01.
2. Provider verification shall reject an attestation if issued more than five minutes in the future, older than 24 hours, expired, revoked, unsigned, invalidly signed, or mismatched with deployed organization, project, model, or contract version.
3. A new session shall be refused unless provider verification remains fresh for the selected maximum duration plus settlement grace period.
4. Warning state shall begin when elapsed duration or accrued trusted spend reaches 80% of its declared bound; a reservation alone shall not enter warning state.
5. Spend shall be represented and compared in integer USD cents; settlement shall conservatively round each charge upward to the nearest cent.
6. Every state-changing lifecycle API shall require a current single-use capability, except the narrowly scoped non-consuming recovery endpoint.
7. Formal models shall use finite state spaces, include invalid and failure inputs, and require coverage of each declared action.
8. Browser-visible failure states shall be explicit and actionable; no provider, media, permission, or evaluation failure may be represented as a successful live interview.
9. Structured logs shall not contain raw media, OpenAI credentials, provider session secrets, capability values, or recovery-cookie values.
10. The product shall retain a testable boundary between production provider adapters and deterministic test adapters.

## Visual Overviews

### Context

```text
┌────────────────────┐                                      ┌───────────────────────┐
│ Participant         │                                      │ Product Operator      │
│ browser             │                                      │ - provider setup      │
│ - microphone        │                                      │ - attestation signing │
│ - camera            │                                      │ - post-merge probes   │
│ - screen share      │                                      └──────────┬────────────┘
└─────────┬───────────┘                                                 │
          │ HTTPS / secure WebSocket                                    │ signed attestation,
          ▼                                                             │ runtime credentials
┌──────────────────────────────────────────────────────────────────────┴───────────────┐
│ Rehearsal v3 — products/video-call-evaluation-v3/                                     │
│                                                                                         │
│  Privacy/readiness UI · provider gate · session authority · evidence/report UI         │
│  server-controlled realtime relay · reservation/settlement · validation tooling        │
└───────────────────────────────┬───────────────────────────────────────────────────────┘
                                │ server-owned provider connection only
                                ▼
                    ┌───────────────────────────────┐
                    │ OpenAI Realtime API            │
                    │ audio + permitted input_image  │
                    │ usage events                   │
                    └───────────────────────────────┘
```

### Component

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│ Next.js application                                                           │
│                                                                              │
│ ┌──────────────────────┐      HTTPS       ┌───────────────────────────────┐ │
│ │ Privacy & Readiness  │ ───────────────► │ Provider Verification Gate    │ │
│ │ Media Controller     │                  │ attestation/config freshness  │ │
│ └──────────┬───────────┘                  └──────────────┬────────────────┘ │
│            │ browser media after verified                 │                  │
│            ▼                                              ▼                  │
│ ┌──────────────────────┐      HTTPS       ┌───────────────────────────────┐ │
│ │ Interview UI         │ ───────────────► │ Session Authority             │ │
│ │ limits/status/report │ ◄─────────────── │ capabilities/reservations     │ │
│ └──────────┬───────────┘                  └───────┬───────────┬───────────┘ │
│            │                                      │           │             │
│            │ framed media/audio                   │           │             │
│            ▼                                      ▼           ▼             │
│ ┌──────────────────────┐                 ┌────────────┐ ┌────────────────┐ │
│ │ Media Capture Adapter│                 │ Realtime   │ │ Evidence &     │ │
│ │ tracks/frame sampler │                 │ Relay      │ │ Evaluation     │ │
│ └──────────────────────┘                 └─────┬──────┘ └────────────────┘ │
│                                                 │                            │
└─────────────────────────────────────────────────┼────────────────────────────┘
                                                  │ server-owned WebSocket
                                                  ▼
                                      ┌──────────────────────┐
                                      │ OpenAI Realtime API  │
                                      └──────────────────────┘
```

### Data Flow

```text
1. Browser → Provider Verification Gate
   Request readiness state; no browser media exists at this point.

2. Provider Verification Gate → Browser
   Fresh verified | blocked(reason). Only fresh verified enables user-initiated capture.

3. Browser → Session Authority
   Create bounded session(maxDurationSeconds, maxSpendCents).

4. Session Authority → Browser
   Session ID, single-use lifecycle capability, Secure/HttpOnly recovery cookie,
   visible limit configuration.

5. Browser → Server-controlled Realtime Relay
   Audio chunks and permitted sampled visual frames, only for active authorized sources.

6. Realtime Relay ↔ OpenAI Realtime API
   Provider audio, contextual follow-ups, server-observed usage events.

7. Relay → Evidence Store / Session Authority
   Structured event evidence, source-state references, trusted usage, settlement state.

8. Browser → Session Authority
   End/recovery/evaluate/retry request with the current capability or scoped recovery cookie.

9. Session Authority → Evaluation Service → Browser
   Evidence-grounded report only after settlement/release and evaluation authorization.
```

### Sequence: End, Settlement, Evaluation, and Lost-Acknowledgement Recovery

```text
Participant       Browser       Session Authority      Relay/Provider       Evaluation
    │                │                   │                    │                │
    │ End interview  │                   │                    │                │
    │───────────────►│ POST /end + cap   │                    │                │
    │                │──────────────────►│ stop relay         │                │
    │                │                   │───────────────────►│ close/usage    │
    │                │                   │◄───────────────────│ trusted usage  │
    │                │                   │ settle/release     │                │
    │                │                   │ successor cap      │                │
    │                │◄ - - lost response│                    │                │
    │                │                   │                    │                │
    │ recovery cookie│ GET /recovery     │                    │                │
    │───────────────►│──────────────────►│ current chain head │                │
    │                │◄──────────────────│ lifecycle status   │                │
    │                │                   │                    │                │
    │ evaluate + cap │──────────────────►│ authorize eval     │                │
    │                │                   │───────────────────────────────────►│
    │                │                   │◄───────────────────────────────────│ report
    │                │◄──────────────────│ evidence-based report               │
    │                │                   │                    │                │
    │                │  timeout/failure  │                    │                │
    │                │◄ - - - - - - - - -│ retry state + successor capability │
```

## Component Boundaries

| Component | Responsibility | Owns | Does not own | Formal posture |
|---|---|---|---|---|
| Foundation and Deterministic Verification | Creates the runnable Next.js/Vitest/Tailwind product shell, deterministic command scripts, factory registration, and verified-facts record. | Product toolchain, test entrypoints, `config/test-commands.v2.toml` registration, repository evidence of verified facts. | Provider credentials, deployed provider configuration. | None |
| Provider Verification Gate | Validates signed provider attestations, freshness, revocation, deployed configuration binding, and session-duration feasibility. | Verification decision and reason codes. | Attestation signing authority, browser media tracks. | Required |
| Browser Media and Disclosure Controller | Displays disclosures and controls user-initiated microphone/camera/screen acquisition, source state, sampling eligibility, verification-invalidation notification handling, and UI truthfulness. | Browser track lifecycle and disclosed source states. | Provider authorization, session settlement, provider secrets. | Required |
| Session Authority and Spend Lifecycle | Creates bounded sessions; issues/consumes capabilities; manages recovery authority, reservations, cutoff, trusted usage, settlement, end, and evaluation authorization. | Authoritative session lifecycle and spend state. | Browser media APIs, report rendering. | Required |
| Server-Controlled Realtime Relay | Maintains the server-owned provider connection; forwards authorized audio and permitted visual frames; emits normalized provider usage and relay events. | Provider connection lifecycle and protocol adaptation. | Browser permission decisions, report policy. | None |
| Evidence and Evaluation Service | Stores session-scoped evidence metadata, validates evidence references, and produces bounded reports. | Evidence ownership/availability checks and report validation. | Provider transport, reservation settlement. | Required |
| Participant Experience | Renders readiness, setup, active interview, limits, recoveries, and report views from authoritative APIs. | Accessible UI composition and participant-readable states. | Security decisions or durable business state. | None |
| Privacy and Retention Store | Persists only permitted reports, structured evidence, usage, settlement, and audit data; expires data by policy. | Retention jobs and redacted persistence schemas. | Raw-media storage. | None |
| Operational Validation Tooling | Provides dry-run/mock probes, runbook, checklist, program-evidence schema/template, and README truthfulness checks. | Committed validation artifacts. | Live credentials, operator execution outcomes before post-merge evidence is committed. | None |

## Component Specs

### Foundation and Deterministic Verification

**Responsibility.** Deliver the first runnable increment: a real Next.js readiness page, application command scripts, Vitest configuration, baseline integration tests, and test-command registration. It also performs the in-repository fact verification required before provider-specific implementation.

**Typed interfaces.**

- `ReadinessStatus = { state: "ready" | "blocked"; supported: boolean; fresh: boolean; capturePermitted: boolean; reasons: VerificationReason[]; checkedAt: string; expiresAt?: string }`
- `VerificationReason = "missing_attestation" | "invalid_signature" | "stale" | "revoked" | "binding_mismatch" | "unsupported_contract" | "insufficient_remaining_freshness"`
- Commands:
  - `npm run build`
  - `npm test`
  - `npm run lint`

**Dependencies.** Node/npm, Next.js, TypeScript, Tailwind, Vitest, and the repository test-command configuration verified in the member’s committed facts record.

**State strategy.** No runtime business state. The component owns committed source, package scripts, tests, `config/test-commands.v2.toml` registration, and `docs/verified-facts.md`.

### Provider Verification Gate

**Responsibility.** Fail closed before capture or live provider behavior by validating the signed attestation and the binding to deployed provider configuration.

**Typed interfaces.**

- `ProviderAttestation = { organizationId: string; projectId: string; modelId: string; providerContractVersion: string; privacyCondition: string; issuedAt: string; expiresAt: string; revocationId: string; signature: string }`
- `DeployedProviderConfig = { organizationId: string; projectId: string; modelId: string; providerContractVersion: string; privacyCondition: string; verificationPublicKeyId: string }`
- `verifyProvider(attestation, deployedConfig, selectedMaxDurationSeconds, settlementGraceSeconds, serverNow): VerificationDecision`
- `VerificationDecision = ReadinessStatus`

**Dependencies.** Deployed public verification key; operator-issued attestation; revocation source; verified provider-contract manifest; server clock.

**State strategy.** Attestations and revocations are immutable input records. The server computes a current decision on every readiness request and rechecks before session creation, capture authorization, and relay continuation. A decision permits a session only when its expiry is at or after server time plus the selected maximum duration plus settlement grace period.

### Browser Media and Disclosure Controller

**Responsibility.** Ensure privacy disclosure precedes capture, independently manage microphone/camera/screen state, and expose accurate current status.

**Typed interfaces.**

- `MediaSelection = { microphone: true; camera: boolean; screen: boolean }`
- `MediaSourceState = "not_requested" | "requesting" | "active" | "denied" | "ended" | "unavailable" | "blocked"`
- `CaptureState = { verification: ReadinessStatus; microphone: MediaSourceState; camera: MediaSourceState; screen: MediaSourceState }`
- `requestSelectedMedia(selection: MediaSelection, readiness: ReadinessStatus): Promise<CaptureState>`
- `sampleVisualContext(source: "camera" | "screen"): Promise<VisualFrameEnvelope | null>`

**Dependencies.** Provider Verification Gate, browser MediaDevices APIs, source-state events, the relay authorization state, and an authenticated server-to-browser session-status channel.

**State strategy.** Browser state is ephemeral. Tracks are stopped immediately on revocation, cutoff, source end, safe termination, navigation cleanup, or explicit participant action. The Session Authority delivers revocation, expiry, cutoff, and authorization-loss notifications over the authenticated active-session channel; the browser also reconciles the authoritative session snapshot on the relay heartbeat interval of no more than 15 seconds if that channel is interrupted. A received invalidation stops all active tracks before any further relay send. Frames are transient and never written to browser persistence.

### Session Authority and Spend Lifecycle

**Responsibility.** Enforce session limits and authorized state transitions, issue capabilities, handle acknowledgement recovery, settle/release reservations, and authorize evaluation only after a valid lifecycle path.

**Typed interfaces.**

- `CreateSessionRequest = { topic: string; preset?: "behavioral" | "technical" | "portfolio"; maxDurationSeconds: number; maxSpendCents: number; mediaSelection: MediaSelection }`
- `SessionSnapshot = { sessionId: string; phase: "ready" | "active" | "ending" | "settling" | "settled" | "evaluation_pending" | "reported" | "blocked" | "failed"; elapsedSeconds: number; maxDurationSeconds: number; reservedCents: number; accruedTrustedCents: number; settledCents?: number; limitState: "normal" | "warning" | "cutoff"; capability?: string }`
- `LifecycleCapability = opaque single-use bearer value scoped to session and action`
- `endSession(sessionId, capability): EndResult`
- `recoverSession(sessionId, recoveryCookie): RecoveryResult`
- `requestEvaluation(sessionId, capability): EvaluationStartResult`
- `retryEvaluation(sessionId, capability): EvaluationStartResult`

**Dependencies.** Provider Verification Gate, Realtime Relay usage records, reservation ledger, tariff schedule, Evidence and Evaluation Service, secure cookie support.

**State strategy.**

- Capability hashes, not raw capabilities, are stored server-side.
- End consumes the submitted lifecycle capability and issues a successor capability.
- Every accepted evaluation or evaluation-retry request consumes its submitted lifecycle capability and atomically issues its successor capability; evaluation completion uses that already-issued successor rather than retaining the producer capability.
- The recovery cookie is opaque, session-bound, Secure, HttpOnly, SameSite, non-consuming, and only authorizes lifecycle-status/current-head discovery.
- Reservations use integer cents. Settlement includes tariff version and trusted provider usage record identifiers.
- Warning and spend cutoff calculations use accrued trusted charges and conservative charges attributable to authorized in-flight provider work, never the full reserved amount by itself. The reservation remains a separate admission-control hold.
- Evaluation authorization requires `settled` or explicit `released` reservation state, a valid successor capability, and a session phase reached from accepted end or cutoff safe-end.

### Server-Controlled Realtime Relay

**Responsibility.** Own the provider connection, relay only authorized active inputs, normalize trusted usage events, and close promptly on end, cutoff, revocation, or authorization loss.

**Typed interfaces.**

- `RelayAuthorization = { sessionId: string; providerModel: string; expiresAt: string; media: { microphone: boolean; camera: boolean; screen: boolean } }`
- `ProviderUsageEvent = { sessionId: string; providerResponseId: string; inputTextTokens?: number; outputTextTokens?: number; inputAudioTokens?: number; outputAudioTokens?: number; cachedInputTokens?: number; imageUnits?: number; observedAt: string; rawUsageSchemaVersion: string }`
- `UsageLedgerEntry = { sessionId: string; providerResponseId: string; tariffVersion: string; chargeKind: "input_text" | "output_text" | "input_audio" | "output_audio" | "cached_input" | "image"; units: number; unroundedUsdMicros: number; chargedCents: number }`
- `VisualFrameEnvelope = { sessionId: string; source: "camera" | "screen"; capturedAt: string; sourceStateVersion: number; bytes: Uint8Array }`
- `RelayEvent = ProviderUsageEvent | { kind: "connection_failed" | "provider_closed" | "source_ended"; sessionId: string; occurredAt: string }`

**Dependencies.** Session Authority authorization, verified provider manifest, OpenAI Realtime API protocol adapter, transient frame sampler.

**State strategy.** The relay stores no raw media. It retains only short-lived in-memory transport buffers, clears them after send/discard, and emits redacted structured events. The tariff adapter maps each supported provider usage modality into a separate `UsageLedgerEntry` using the applicable verified tariff version; every entry is rounded upward independently to integer cents. If provider documentation does not support a modality-specific usage field or tariff mapping, that modality remains disabled rather than being estimated as a supported charge.

### Evidence and Evaluation Service

**Responsibility.** Validate session-owned evidence and generate a structured report whose claims remain within recorded evidence and fairness constraints.

**Typed interfaces.**

- `EvidenceRecord = { id: string; sessionId: string; sourceKind: "participant_statement" | "session_event" | "visual_context"; capturedAt: string; sourceAvailable: boolean; transmittedToProvider: boolean; contentSummary: string }`
- `EvaluationReport = { sessionId: string; strengths: FeedbackItem[]; opportunities: FeedbackItem[]; nextActions: FeedbackItem[]; limitations: string[]; disclaimer: string }`
- `FeedbackItem = { text: string; evidenceIds: string[]; kind: "observation" | "coaching" | "next_action" }`
- `validateReport(report, evidence): ValidationResult`

**Dependencies.** Settled/released session authorization, session-scoped evidence repository, evaluation provider adapter, fairness validator.

**State strategy.** Evidence identifiers are stable and session-scoped. Report rows may reference only same-session, available evidence. Visual evidence additionally requires active authorized source and provider transmission at capture; participant statements and session events require their own recorded source-specific validity rather than visual-source transmission. Report retention is capped at 24 hours.

### Participant Experience

**Responsibility.** Present authoritative readiness, media, limit, failure, recovery, and report states clearly without inferring hidden system state.

**Dependencies.** All browser-facing API contracts.

**State strategy.** UI state is reconstructible from server snapshots plus current browser track events. It never stores provider credentials or lifecycle secrets in local storage.

### Privacy and Retention Store

**Responsibility.** Enforce retention windows, redaction, and deletion/expiry for allowed persisted data.

**Dependencies.** Session Authority, Evidence and Evaluation Service, job scheduler, database.

**State strategy.** Raw media and sampled frames are prohibited persistence types. Reports and structured evidence expire within 24 hours. Aggregate provider usage, settlement, reservation, and audit records expire within 90 days.

### Operational Validation Tooling

**Responsibility.** Supply committed dry-run/mock validation and a repeatable operator procedure for post-merge live validation.

**Dependencies.** Product command scripts, runtime environment variables only for non-dry-run operation, and committed evidence schema.

**State strategy.** Tooling produces local probe output and validates committed JSON evidence; it does not embed credentials or claim that live validation ran.

## Contracts

### Provider-Verification Contract

1. The browser may initiate capture only after `capturePermitted === true`.
2. `capturePermitted` is true only when all signature, provider binding, privacy condition, freshness, revocation, contract support, and remaining-freshness checks succeed.
3. The verification gate is evaluated using server time.
4. A verification decision becomes invalid immediately on a detected revocation or binding mismatch.
5. A relay authorization expires no later than the supporting verification decision.
6. The active-session status channel shall deliver a detected verification revocation, expiry, binding mismatch, cutoff, or authorization loss to the browser, and the browser shall stop active tracks on receipt; interrupted delivery is reconciled by an authoritative snapshot no later than the 15-second relay heartbeat interval.

### Capability and Recovery Contract

1. State-changing lifecycle actions require a current single-use capability.
2. Accepted action capabilities are consumed atomically with successor issuance.
3. The recovery credential is not a substitute lifecycle capability.
4. The recovery credential can only retrieve session lifecycle status and the current capability-chain head.
5. Recovery uses the current valid chain head and remains valid after a producer capability is consumed.
6. A recovery credential expires at report expiry or server revocation, whichever comes first.

### Spend and Settlement Contract

1. A reservation is an admission-control hold for the declared maximum spend and is not accrued spend.
2. Warning and cutoff thresholds use accrued trusted charges plus conservative charges attributable to authorized in-flight provider work; they shall not use the reservation amount as evidence of spend.
3. The tariff adapter shall create a separate ledger entry for each supported input-text, output-text, input-audio, output-audio, cached-input, and image charge category.
4. Each ledger entry shall retain its tariff version, provider usage record identifier, source unit count, unrounded amount, and individually upward-rounded integer-cent charge.
5. Unsupported or unverified usage categories shall not be enabled for live provider behavior.

### Evidence Contract

1. Every substantive report item must carry one or more same-session evidence identifiers.
2. Visual evidence is valid only when its source was active, authorized, transmitted, and recorded at capture.
3. Participant-statement and session-event evidence is valid only when its respective source-specific record is available and session-owned; it does not require visual-source availability or transmission.
4. Camera/screen absence, failure, denial, or termination is not evaluative evidence.
5. Prohibited evaluation dimensions include protected traits, appearance, accent, disability, identity, socioeconomic background, and visual-source availability.

### Realtime-Relay Contract

1. Browser-to-provider transport is mediated by an application-controlled server relay.
2. The browser receives no OpenAI API key, provider session secret, or reusable provider authorization.
3. Audio relay and visual-frame relay cease on end, cutoff, revocation, authorization loss, or safe termination.
4. Visual context is bounded sampled still frames only, never a claim of continuous video analysis.

## Data Flows

### Readiness and Capture Flow

1. Participant opens the product.
2. Browser requests `GET /api/readiness`.
3. Server validates the provider attestation and configuration binding.
4. Browser renders disclosure and either a blocked state or media-selection controls.
5. Only after a fresh verified result and a participant action does the browser call `getUserMedia` and/or `getDisplayMedia`.
6. Browser track events update the UI and relay authorization state.
7. Any later verification revocation/expiry terminates authorized relay and active tracks through the authenticated server-to-browser session-status channel; a disconnected browser reconciles against the authoritative snapshot within the bounded heartbeat interval.

### Active Interview Flow

1. Browser creates a bounded session.
2. Session Authority reserves the declared maximum spend.
3. Relay establishes a server-owned provider connection.
4. Browser relays microphone audio through the application server.
5. Active selected visual sources provide bounded sampled frames.
6. Relay emits trusted provider usage events and modality-specific rounded ledger entries to Session Authority.
7. Session Authority updates accrued spend, time/spend warning or cutoff state, and reservation state independently.
8. Browser displays the current authoritative session snapshot.

### End and Evaluation Flow

1. Participant ends, or the system reaches a duration/spend cutoff.
2. Session Authority transitions out of active state and stops relay authorization.
3. Relay closes the provider connection and submits trusted usage.
4. Session Authority settles or releases the reservation.
5. The successor capability becomes available directly or through scoped recovery.
6. Evaluation begins only after settlement/release.
7. Evidence and Evaluation Service validates report evidence references and returns the report.
8. Report expires no later than 24 hours after availability.

## API Contracts

All JSON API responses shall use a common response envelope containing an explicit `schemaVersion`. Every JSON request body shall contain an explicit `schemaVersion`; endpoints without a request body have no request version field. A server shall reject an unsupported request schema version and a client shall reject an unsupported response schema version.

`ApiRequest<T> = T & { schemaVersion: string }` and `ApiResponse<T> = { schemaVersion: string; data: T }`. The request and response types shown below are payload types and shall be carried in these respective envelopes.

| Path / Method | Request | Response | Auth / limits | Versioning |
|---|---|---|---|---|
| `GET /api/readiness` | None | `ReadinessStatus` (canonical verification decision, including `capturePermitted`) | Public; rate-limited per IP/session | Common response envelope `schemaVersion` |
| `POST /api/sessions` | `CreateSessionRequest` | `SessionSnapshot`, recovery cookie | Requires fresh verification; rate-limited per browser session | Common request/response `schemaVersion` |
| `POST /api/sessions/{id}/relay-token` | Current lifecycle capability | Ephemeral relay authorization | Single-use capability; authorization lifetime bounded by verification | Common request/response `schemaVersion` |
| `POST /api/sessions/{id}/end` | `{ capability: string }` | `{ snapshot: SessionSnapshot; successorCapability?: string }` | Single-use current capability | Common request/response `schemaVersion`; idempotency is recovered through recovery endpoint, not reused producer capability |
| `GET /api/sessions/{id}/recovery` | Recovery cookie | `{ snapshot: SessionSnapshot; currentCapability?: string }` | Secure/HttpOnly session-bound cookie; no mutation | Common response envelope `schemaVersion` |
| `POST /api/sessions/{id}/evaluation` | `{ capability: string }` | `{ status: "started" \| "complete"; report?: EvaluationReport; successorCapability?: string }` | Requires settled/released reservation and successor capability | Common request/response `schemaVersion` |
| `POST /api/sessions/{id}/evaluation/retry` | `{ capability: string }` | Same as evaluation response | Requires authorized retry state | Common request/response `schemaVersion` |
| `GET /api/sessions/{id}/report` | Current lifecycle capability | `EvaluationReport` | Requires the current session lifecycle capability; available only during report-retention period | Common response envelope `schemaVersion` |

**Authentication.** Participant state-changing requests use opaque single-use capabilities. Report retrieval uses the current lifecycle capability without consuming it. Recovery uses only the scoped recovery cookie. Operator-only runtime verification uses environment-supplied credentials outside repository content. Report retrieval shall not refresh, extend, or otherwise alter the capability lifetime or report-retention expiry.

**Rate limits.** At minimum: readiness 30 requests/minute/IP; session creation 5/hour/browser session; lifecycle mutation 20/minute/session; report retrieval 60/minute/session. Exact storage-backed enforcement is implementation-owned.

## Data Model

```text
ProviderAttestation 1 ───── 0..* VerificationDecision
VerificationDecision 1 ──── 0..* Session
Session               1 ──── 1 Reservation
Session               1 ──── 0..* CapabilityRecord
Session               1 ──── 0..* EvidenceRecord
Session               1 ──── 0..* ProviderUsageRecord
Session               1 ──── 0..* UsageLedgerEntry
Session               1 ──── 0..1 EvaluationReport
EvaluationReport      1 ──── 1..* FeedbackItem
FeedbackItem          * ──── 1..* EvidenceRecord
```

| Entity | Key fields | Lifecycle |
|---|---|---|
| `ProviderAttestation` | binding identifiers, privacy condition, issued/expiry times, revocation ID, signature | Issued by operator; validated at runtime; expires/revokes |
| `Session` | ID, phase, limits, accrued trusted cents, media selection, timestamps | Created → active → ending/settling → settled/released → reported/failed/expired |
| `Reservation` | reserved cents, settled cents, tariff version, status | Reserved before provider use; settled/released before evaluation |
| `CapabilityRecord` | hash, action scope, predecessor, consumed/expiry state | Issued, consumed atomically, successor issued, expired |
| `RecoveryAuthority` | cookie hash, session ID, expiry, revoked state | Issued once at creation; non-consuming; expires/revokes |
| `ProviderUsageRecord` | provider response ID, normalized usage, observed time | Accepted only from server relay; retained ≤90 days |
| `UsageLedgerEntry` | provider response ID, tariff version, charge kind, units, unrounded amount, charged cents | Derived from trusted usage; each charge rounded upward; retained ≤90 days |
| `EvidenceRecord` | session ownership, source status, timestamps, summary | Created during session; expires ≤24 hours |
| `EvaluationReport` | report body, evidence references, limitations | Created after authorization; available ≤24 hours |
| `AuditRecord` | action class, actor category, result, redacted metadata | Retained ≤90 days |

## Security

### Threat Model

| Threat | Control |
|---|---|
| Browser captures media before privacy/provider verification | Server readiness gate plus browser controller guard; tests and formal model |
| Provider credential exfiltration | Server-controlled relay; no browser provider secrets |
| Replay of consumed lifecycle credential | Atomic capability consumption; successor issuance; consumed-hash rejection |
| Lost acknowledgement leaves participant stranded | Separate non-consuming session-bound recovery authority |
| Evaluation before cost settlement | Session phase and reservation-status authorization guard |
| Cross-session evidence injection | Session-owned evidence IDs and report validator |
| Fabricated visual claims | Source availability/transmission metadata required for visual claims |
| Provider configuration drift | Attestation binding, freshness, revocation, runtime gate, operator procedure |
| Revocation leaves active browser capture running | Authenticated invalidation channel, bounded heartbeat reconciliation, immediate browser track stop |
| Raw-media persistence | No persistence schema for raw media/frame payloads; transient-memory-only relay |
| Logging secrets/media | Structured redaction and allowlisted log fields |

### RBAC / ABAC

- **Participant:** may access only their session using current capability or scoped recovery cookie.
- **Session Authority:** may mutate session state only when lifecycle preconditions and authorization rules pass.
- **Relay:** may send provider traffic only for currently authorized active sessions.
- **Operator:** may issue/revoke attestation outside repository and execute post-merge probes.
- **Evaluation Service:** may read only settled/released session evidence and may write only validated reports.

### Encryption and Secret Management

- HTTPS/WSS in transit; database encryption at rest through deployment controls.
- OpenAI credentials, attestation signing keys, and provider-project identifiers requiring secrecy are runtime environment secrets.
- Recovery cookies use `Secure`, `HttpOnly`, and `SameSite` attributes.
- Capability and recovery values are stored only as one-way hashes.
- No raw media, frame payload, credential, capability, or cookie value is written to structured logs.

## Resilience

| Failure | Policy |
|---|---|
| Verification unavailable/stale/revoked | Fail closed before capture; show blocked reason and retry path where appropriate |
| Verification revoked/expired during active session | Server closes relay and emits session invalidation; browser stops active tracks on receipt and reconciles within the 15-second heartbeat bound if disconnected |
| Permission denied | Keep source disabled; describe affected capability and recovery steps |
| Camera/screen track ends | Stop sampling that source; update UI; prevent later visual claims |
| Realtime connection failure | No simulated interview; present recoverable failure or safe-end state |
| Provider usage missing/malformed | Mark reservation unsettled/stuck; block evaluation; provide recovery status |
| End response lost | Recover current chain head through recovery cookie |
| Recovery cookie misuse or replay | Reject cross-session cookies, revoked/expired cookie hashes, and invalid session binding; concurrent recovery is read-only and returns the same authoritative current head |
| Evaluation timeout | Preserve authorized retry state after settlement |
| Spend/duration cutoff | Stop provider relay, transition through safe end and settlement |
| Retry policy | No blind retries for state-changing operations; recovery discovers authoritative state first |
| Timeout policy | Readiness ≤5 seconds; session mutation ≤10 seconds; relay heartbeat ≤15 seconds; evaluation request ≤30 seconds, then explicit retry/recovery state |

Circuit breaking applies to provider connection establishment after a bounded number of failures. The fallback is a truthful blocked or safe-end state, never prerecorded or simulated AI behavior.

## Observability

### Metrics

| Metric | Unit | Threshold / use |
|---|---:|---|
| `rehearsal_verification_block_total` | count | Alert on sustained increase by reason |
| `rehearsal_capture_before_verification_total` | count | Must remain 0 |
| `rehearsal_active_sessions` | count | Capacity monitoring |
| `rehearsal_cutoff_total` | count | Split by duration/spend/provider verification |
| `rehearsal_reservation_stuck_total` | count | Alert if >0 for 15 minutes |
| `rehearsal_settlement_latency_ms` | milliseconds | Investigate p95 >30,000 ms |
| `rehearsal_evaluation_success_ratio` | ratio | Investigate <99% over rolling 24 hours |
| `rehearsal_recovery_success_ratio` | ratio | Investigate <99% over rolling 24 hours |
| `rehearsal_report_invalid_evidence_total` | count | Must be 0 for production-generated reports |
| `rehearsal_live_probe_result` | categorical | Recorded only by committed post-merge evidence |

### Structured Logging

Required fields: `event`, `session_id`, `request_id`, `phase`, `verification_state`, `limit_state`, `reservation_state`, `provider_contract_version`, `tariff_version`, `outcome`, and redacted failure classification.

Prohibited fields: raw media, sampled frame bytes, transcript content unless explicitly approved as a redacted structured evidence summary, provider credentials, session secrets, capabilities, cookies, and attestation signatures.

### Tracing and Alerting

- Trace readiness verification, session creation, relay establishment, end, settlement, evaluation, retry, and recovery using a shared request/session correlation ID.
- Alert on capture-before-verification, unsettled reservation age, provider verification failure-rate spikes, and evaluation authorization attempted before settlement.
- Live validation outcomes are not inferred from runtime telemetry; they require committed operator evidence.

## Plan

### Phasing and Milestones

1. **Foundation and deterministic verification**
   - Create a runnable readiness application, `build`/`test`/`lint` scripts, deterministic factory registration at `config/test-commands.v2.toml`, and integration tests.
   - Verify and commit provider/test-command facts in `products/video-call-evaluation-v3/docs/verified-facts.md`.
   - Milestone: member 01 is a working application increment, not a scaffold.

2. **Provider gate and privacy-first media flow**
   - Implement attestation validation, freshness, binding/revocation checks, blocked states, disclosures, the canonical `ReadinessStatus` decision from verification gate through `GET /api/readiness` to the media controller, media acquisition guard requiring explicit `capturePermitted === true`, authenticated invalidation delivery, and bounded snapshot reconciliation.
   - Add formal model and deterministic tests for invalid/stale/revoked/future/binding-mismatch/unsupported-contract/privacy-condition/insufficient-remaining-freshness paths and for preservation of `supported`, `fresh`, and `capturePermitted` through the browser-facing readiness response and media-acquisition boundary.
   - Milestone: no browser capture can occur before verified readiness.

3. **Bounded realtime interview**
   - Implement session creation, server-controlled relay, explicit source states, duration/spend displays, warning/cutoff behavior based on accrued trusted spend rather than reservation amount, and transient visual sampling.
   - Milestone: real adapter path exists; test adapter remains explicitly non-production.

4. **Lifecycle, spend settlement, recovery**
   - Implement reservations, modality-specific trusted usage normalization, per-charge conservative tariff rounding, settlement/release, lifecycle capabilities, recovery cookie, successor issuance for every accepted lifecycle mutation, and cutoff-safe end.
   - Add the lifecycle formal model and action coverage.
   - Add deterministic tests for cross-session recovery-cookie use, expired/revoked cookie rejection, concurrent recovery, recovery after report expiry, consumed-capability rejection, and successor recovery after lost acknowledgements.
   - Milestone: nominal path reaches report authorization; stuck reservations block evaluation.

5. **Evidence-grounded evaluation**
   - Implement evidence validation, source-kind-specific validity rules, fairness constraints, report rendering, retry flow, expiry, and formal evidence model.
   - Add deterministic tests that report retrieval cannot cross session boundaries or extend either the lifecycle-capability lifetime or report-retention expiry.
   - Milestone: report claims are session-scoped, evidence-linked, and policy-bounded.

6. **Operational validation**
   - Implement committed dry-run/mock probes, runbook, checklist, program-evidence schema/template, and README truthfulness validation.
   - Milestone: merge acceptance runs without credentials/hardware; operator has a documented post-merge live-validation path.

### Technical Risks

| Risk | Mitigation |
|---|---|
| Required provider feature or ZDR condition is unsupported | Commit verified facts, leave capability disabled, and escalate rather than weaken contract |
| Provider usage events cannot safely settle reservations | Fail closed; block evaluation; document exact supported settlement source |
| Provider usage lacks modality-specific tariff inputs | Leave the affected modality disabled until committed verified facts support normalized units and conservative tariff mapping |
| Relay latency harms conversational quality | Measure relay timing; keep server path narrow; use bounded timeout and safe failure |
| Capability/recovery design becomes self-contradictory | Implement and model separate recovery authority before evaluation retry UI |
| Formal state space grows too large | Keep bounded enums/counters, small constants, and explicit state constraints |
| Test harness registration differs from assumptions | Verify actual configuration in member 01 and commit findings with implementation |
| README drifts from shipped behavior | Final operational-validation component owns README truthfulness checklist |

### Confidence-Weighted Estimates

| Phase | Confidence | Estimated effort |
|---|---:|---:|
| Foundation and verification | 85% | 12% |
| Provider gate/media controls | 70% | 20% |
| Realtime relay/interview | 60% | 24% |
| Lifecycle/spend/recovery/formal model | 60% | 24% |
| Evidence/evaluation/report | 75% | 12% |
| Operational validation | 85% | 8% |

## Build Order Rationale

The decomposition stage shall derive dependency edges from this explicit order:

1. **Foundation and Deterministic Verification**
2. **Provider Verification Gate**
3. **Browser Media and Disclosure Controller**
4. **Session Authority and Spend Lifecycle**
5. **Server-Controlled Realtime Relay**
6. **Evidence and Evaluation Service**
7. **Participant Experience**
8. **Privacy and Retention Store**
9. **Operational Validation Tooling**

**Rationale.**

- Foundation is first because the epic requires deterministic build/test/lint execution and factory registration from member 01. It must also produce a runnable readiness behavior, not merely repository scaffolding.
- Provider verification precedes every media component because no permission prompt, browser track, relay, or session may exist before verification passes.
- Browser media and disclosure controls follow the gate because their central correctness condition is enforcement of the gate, with honest participant-visible state.
- Session Authority precedes the relay because only server-authoritative lifecycle, reservation, capability, and verification state can authorize provider activity.
- The Realtime Relay follows Session Authority because it consumes session authorization and emits trusted usage required by settlement.
- Evidence and Evaluation follows the relay/lifecycle because report authorization depends on settled/released reservations and recorded session evidence.
- Participant Experience can parallelize internally after the required API contracts stabilize, but its active-interview/report screens must consume authoritative states rather than invent lifecycle rules.
- Retention storage follows core data models so expiry and redaction rules apply to actual persisted entities.
- Operational Validation Tooling is last because it validates the shipped integration, while remaining mergeable through dry-run/mock behavior and committed documentation alone.

The first member must combine fact verification and implementation in one commit-deliverable member. It must not defer repository/provider fact verification to a later discovery-only task.

## Cross-Boundary Impact Analysis

| Boundary change | Downstream consumer | Required contract update |
|---|---|---|
| Readiness verification API | Participant web UI | UI must render blocked states and must not invoke media APIs until `capturePermitted` is true |
| Provider attestation/config binding | Session Authority, Relay, Operator procedure | Session creation and relay authorization must reject stale/revoked/mismatched decisions; runbook must describe issuance/revocation |
| Verification invalidation notification | Browser media controller, Relay, Participant Experience | Server must push revocation/expiry/cutoff state; browser must stop active tracks on receipt and reconcile within the heartbeat bound |
| Lifecycle capability contract | Browser UI, Session Authority, Evaluation Service | Browser must discard consumed capabilities; server must issue successors atomically; evaluation requires current successor |
| Recovery-cookie contract | Browser UI, Session Authority | Browser uses recovery only after ambiguous acknowledgement; endpoint returns status/current head but cannot mutate state |
| Trusted usage/settlement event | Session Authority, Evaluation Service, observability | Evaluation must reject unsettled sessions; metrics and audit must use normalized trusted usage only |
| Modality-specific tariff ledger | Session Authority, Relay, observability | Relay must normalize supported provider units into independently upward-rounded integer-cent entries using a committed tariff version |
| Evidence record schema | Evaluation Service, report UI, persistence store | Report renderer must display limitations/evidence links; storage must enforce session ownership and expiry |
| Visual-source state | Browser media controller, Relay, Evaluation Service | Relay must omit inactive/unavailable sources; evaluator must reject unsupported visual claims |
| Retention policy | Persistence store, UI disclosures, runbook | UI disclosure and operational procedure must distinguish application retention from provider data-control posture |
| Live-validation artifacts | Operator, program evidence consumers | Dry-run probes must run without credentials; operator commits post-merge results under `docs/reports/rehearsal-v3/` |

There are no existing v3 mobile, native, external customer API, or background-worker consumers in the supplied repository map. Existing v1 and v2 products are explicit read-only comparison baselines and are not consumers to modify.

```design-manifest.v1
{"schema_version":"design-manifest.v1","components":[{"name":"Foundation and Deterministic Verification","formal":"none","justification":"This component owns build scripts, the permitted factory registration, and committed verification artifacts; it holds no concurrent or ordering-sensitive runtime state."},{"name":"Provider Verification Gate","formal":"required","invariants":["INV-2"],"spec":{"module":"RehearsalProviderGate","tla":"---- MODULE RehearsalProviderGate ----\nEXTENDS Naturals\nCONSTANTS Times, FutureSkew, MaxAge\nVARIABLES signature, organizationBinding, projectBinding, modelBinding, contractBinding, contractSupported, attestationPrivacyCondition, deployedPrivacyCondition, issued, now, expires, revoked, selectedDuration, settlementGrace, permitted\n\nSupportedPrivacyConditions == {\"zdr\", \"no_training\"}\n\nFresh ==\n  /\\ signature = \"ok\"\n  /\\ organizationBinding = \"match\"\n  /\\ projectBinding = \"match\"\n  /\\ modelBinding = \"match\"\n  /\\ contractBinding = \"match\"\n  /\\ contractSupported = \"supported\"\n  /\\ attestationPrivacyCondition \\in SupportedPrivacyConditions\n  /\\ deployedPrivacyCondition \\in SupportedPrivacyConditions\n  /\\ attestationPrivacyCondition = deployedPrivacyCondition\n  /\\ revoked = FALSE\n  /\\ issued <= now + FutureSkew\n  /\\ now <= expires\n  /\\ now - issued <= MaxAge\n  /\\ now + selectedDuration + settlementGrace <= expires\n\nInit ==\n  /\\ signature \\in {\"ok\", \"bad\"}\n  /\\ organizationBinding \\in {\"match\", \"mismatch\"}\n  /\\ projectBinding \\in {\"match\", \"mismatch\"}\n  /\\ modelBinding \\in {\"match\", \"mismatch\"}\n  /\\ contractBinding \\in {\"match\", \"mismatch\"}\n  /\\ contractSupported \\in {\"supported\", \"unsupported\"}\n  /\\ attestationPrivacyCondition \\in {\"zdr\", \"no_training\", \"unsupported\"}\n  /\\ deployedPrivacyCondition \\in {\"zdr\", \"no_training\", \"unsupported\"}\n  /\\ issued \\in Times\n  /\\ now \\in Times\n  /\\ expires \\in Times\n  /\\ revoked \\in BOOLEAN\n  /\\ selectedDuration \\in {0, 1, 2}\n  /\\ settlementGrace \\in {0, 1}\n  /\\ permitted = FALSE\n\nCheck ==\n  /\\ permitted' = Fresh\n  /\\ UNCHANGED <<signature, organizationBinding, projectBinding, modelBinding, contractBinding, contractSupported, attestationPrivacyCondition, deployedPrivacyCondition, issued, now, expires, revoked, selectedDuration, settlementGrace>>\n\nAdvance ==\n  /\\ now < 3\n  /\\ now' = now + 1\n  /\\ permitted' = FALSE\n  /\\ UNCHANGED <<signature, organizationBinding, projectBinding, modelBinding, contractBinding, contractSupported, attestationPrivacyCondition, deployedPrivacyCondition, issued, expires, revoked, selectedDuration, settlementGrace>>\n\nRevoke ==\n  /\\ revoked = FALSE\n  /\\ revoked' = TRUE\n  /\\ permitted' = FALSE\n  /\\ UNCHANGED <<signature, organizationBinding, projectBinding, modelBinding, contractBinding, contractSupported, attestationPrivacyCondition, deployedPrivacyCondition, issued, now, expires, selectedDuration, settlementGrace>>\n\nRefresh ==\n  /\\ signature' = \"ok\"\n  /\\ organizationBinding' = \"match\"\n  /\\ projectBinding' = \"match\"\n  /\\ modelBinding' = \"match\"\n  /\\ contractBinding' = \"match\"\n  /\\ contractSupported' = \"supported\"\n  /\\ attestationPrivacyCondition' \\in SupportedPrivacyConditions\n  /\\ deployedPrivacyCondition' \\in SupportedPrivacyConditions\n  /\\ issued' = now\n  /\\ expires' = 3\n  /\\ revoked' = FALSE\n  /\\ selectedDuration' \\in {0, 1, 2}\n  /\\ settlementGrace' \\in {0, 1}\n  /\\ permitted' = FALSE\n  /\\ UNCHANGED now\n\nNext == Check \\/ Advance \\/ Revoke \\/ Refresh\n\n\\* verifies INV-2\nCaptureRequiresFreshVerification == permitted => Fresh\n\nSpec == Init /\\ [][Next]_<<signature, organizationBinding, projectBinding, modelBinding, contractBinding, contractSupported, attestationPrivacyCondition, deployedPrivacyCondition, issued, now, expires, revoked, selectedDuration, settlementGrace, permitted>>\n====","cfg":"CONSTANTS\n  Times = {0, 1, 2, 3}\n  FutureSkew = 1\n  MaxAge = 2\nSPECIFICATION Spec\nINVARIANT CaptureRequiresFreshVerification\nCHECK_DEADLOCK FALSE"}},{"name":"Browser Media and Disclosure Controller","formal":"required","invariants":["INV-2","INV-3","INV-10","INV-12"],"spec":{"module":"RehearsalMediaController","tla":"---- MODULE RehearsalMediaController ----\nVARIABLES verification, mic, camera, screen, disclosedMic, disclosedCamera, disclosedScreen, visualSent\n\nInit ==\n  /\\ verification = \"blocked\"\n  /\\ mic = \"off\"\n  /\\ camera = \"off\"\n  /\\ screen = \"off\"\n  /\\ disclosedMic = \"off\"\n  /\\ disclosedCamera = \"off\"\n  /\\ disclosedScreen = \"off\"\n  /\\ visualSent = FALSE\n\nVerifyFresh ==\n  /\\ verification = \"blocked\"\n  /\\ verification' = \"fresh\"\n  /\\ UNCHANGED <<mic, camera, screen, disclosedMic, disclosedCamera, disclosedScreen, visualSent>>\n\nVerifyRejected ==\n  /\\ verification = \"blocked\"\n  /\\ UNCHANGED <<verification, mic, camera, screen, disclosedMic, disclosedCamera, disclosedScreen, visualSent>>\n\nAcquireMic ==\n  /\\ verification = \"fresh\" /\\ mic = \"off\"\n  /\\ mic' = \"on\" /\\ disclosedMic' = \"on\"\n  /\\ UNCHANGED <<verification, camera, screen, disclosedCamera, disclosedScreen, visualSent>>\n\nAcquireCamera ==\n  /\\ verification = \"fresh\" /\\ camera = \"off\"\n  /\\ camera' = \"on\" /\\ disclosedCamera' = \"on\"\n  /\\ UNCHANGED <<verification, mic, screen, disclosedMic, disclosedScreen, visualSent>>\n\nAcquireScreen ==\n  /\\ verification = \"fresh\" /\\ screen = \"off\"\n  /\\ screen' = \"on\" /\\ disclosedScreen' = \"on\"\n  /\\ UNCHANGED <<verification, mic, camera, disclosedMic, disclosedCamera, visualSent>>\n\nSendVisual ==\n  /\\ verification = \"fresh\"\n  /\\ (camera = \"on\" \\/ screen = \"on\")\n  /\\ visualSent' = TRUE\n  /\\ UNCHANGED <<verification, mic, camera, screen, disclosedMic, disclosedCamera, disclosedScreen>>\n\nStopMic ==\n  /\\ mic = \"on\"\n  /\\ mic' = \"off\" /\\ disclosedMic' = \"off\"\n  /\\ UNCHANGED <<verification, camera, screen, disclosedCamera, disclosedScreen, visualSent>>\n\nStopCamera ==\n  /\\ camera = \"on\"\n  /\\ camera' = \"off\" /\\ disclosedCamera' = \"off\"\n  /\\ visualSent' = IF screen = \"on\" THEN visualSent ELSE FALSE\n  /\\ UNCHANGED <<verification, mic, screen, disclosedMic, disclosedScreen>>\n\nStopScreen ==\n  /\\ screen = \"on\"\n  /\\ screen' = \"off\" /\\ disclosedScreen' = \"off\"\n  /\\ visualSent' = IF camera = \"on\" THEN visualSent ELSE FALSE\n  /\\ UNCHANGED <<verification, mic, camera, disclosedMic, disclosedCamera>>\n\nRevoke ==\n  /\\ verification = \"fresh\"\n  /\\ verification' = \"blocked\"\n  /\\ mic' = \"off\" /\\ camera' = \"off\" /\\ screen' = \"off\"\n  /\\ disclosedMic' = \"off\" /\\ disclosedCamera' = \"off\" /\\ disclosedScreen' = \"off\"\n  /\\ visualSent' = FALSE\n\nNext == VerifyFresh \\/ VerifyRejected \\/ AcquireMic \\/ AcquireCamera \\/ AcquireScreen \\/ SendVisual \\/ StopMic \\/ StopCamera \\/ StopScreen \\/ Revoke\n\n\\* verifies INV-2\nNoCaptureBeforeVerification ==\n  (mic = \"on\" \\/ camera = \"on\" \\/ screen = \"on\") => verification = \"fresh\"\n\n\\* verifies INV-3\nNoUnavailableSourcePresentedAsLive ==\n  (mic = \"off\" => disclosedMic = \"off\") /\\\n  (camera = \"off\" => disclosedCamera = \"off\") /\\\n  (screen = \"off\" => disclosedScreen = \"off\")\n\n\\* verifies INV-10\nDisclosureMatchesActiveSources ==\n  mic = disclosedMic /\\ camera = disclosedCamera /\\ screen = disclosedScreen\n\n\\* verifies INV-12\nVisualTransmissionIsAuthorized ==\n  visualSent => verification = \"fresh\" /\\ (camera = \"on\" \\/ screen = \"on\")\n\nSpec == Init /\\ [][Next]_<<verification, mic, camera, screen, disclosedMic, disclosedCamera, disclosedScreen, visualSent>>\n====","cfg":"SPECIFICATION Spec\nINVARIANT NoCaptureBeforeVerification\nINVARIANT NoUnavailableSourcePresentedAsLive\nINVARIANT DisclosureMatchesActiveSources\nINVARIANT VisualTransmissionIsAuthorized\nCHECK_DEADLOCK FALSE"}},{"name":"Session Authority and Spend Lifecycle","formal":"required","invariants":["INV-4","INV-5","INV-6","INV-7"],"spec":{"module":"RehearsalSessionLifecycle","tla":"---- MODULE RehearsalSessionLifecycle ----\nEXTENDS Naturals\nCONSTANTS MaxSpend\nVARIABLES scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report\n\nInit ==\n  /\\ scenario \\in {\"nominal\", \"cutoff\"}\n  /\\ phase = \"active\"\n  /\\ reservation = \"reserved\"\n  /\\ providerOpen = TRUE\n  /\\ usage = \"missing\"\n  /\\ capability = \"end_head\"\n  /\\ recoveryValid = TRUE\n  /\\ lostAck = FALSE\n  /\\ acceptedEnd = FALSE\n  /\\ report = FALSE\n\nEnd ==\n  /\\ scenario = \"nominal\" /\\ phase = \"active\" /\\ capability = \"end_head\"\n  /\\ phase' = \"ended\"\n  /\\ providerOpen' = FALSE\n  /\\ capability' = \"evaluation_head\"\n  /\\ acceptedEnd' = TRUE\n  /\\ UNCHANGED <<scenario, reservation, usage, recoveryValid, lostAck, report>>\n\nForceCutoff ==\n  /\\ scenario = \"cutoff\" /\\ phase = \"active\"\n  /\\ phase' = \"ended\"\n  /\\ providerOpen' = FALSE\n  /\\ capability' = \"evaluation_head\"\n  /\\ acceptedEnd' = FALSE\n  /\\ UNCHANGED <<scenario, reservation, usage, recoveryValid, lostAck, report>>\n\nUsageArrives ==\n  /\\ phase = \"ended\" /\\ usage = \"missing\"\n  /\\ usage' = \"trusted\"\n  /\\ UNCHANGED <<scenario, phase, reservation, providerOpen, capability, recoveryValid, lostAck, acceptedEnd, report>>\n\nSettle ==\n  /\\ phase = \"ended\" /\\ usage = \"trusted\" /\\ reservation = \"reserved\"\n  /\\ phase' = \"settled\"\n  /\\ reservation' = \"settled\"\n  /\\ UNCHANGED <<scenario, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>\n\nStuckReservation ==\n  /\\ phase = \"ended\" /\\ usage = \"missing\" /\\ reservation = \"reserved\"\n  /\\ reservation' = \"stuck\"\n  /\\ UNCHANGED <<scenario, phase, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>\n\nResolveStuck ==\n  /\\ reservation = \"stuck\" /\\ usage = \"trusted\"\n  /\\ phase' = \"settled\"\n  /\\ reservation' = \"released\"\n  /\\ UNCHANGED <<scenario, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>\n\nLoseAcknowledgement ==\n  /\\ phase = \"ended\" /\\ capability = \"evaluation_head\" /\\ lostAck = FALSE\n  /\\ lostAck' = TRUE\n  /\\ UNCHANGED <<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, acceptedEnd, report>>\n\nRecoverHead ==\n  /\\ lostAck = TRUE /\\ recoveryValid = TRUE\n  /\\ lostAck' = FALSE\n  /\\ UNCHANGED <<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, acceptedEnd, report>>\n\nRequestEvaluation ==\n  /\\ phase = \"settled\" /\\ capability = \"evaluation_head\" /\\ lostAck = FALSE\n  /\\ phase' = \"evaluating\"\n  /\\ capability' = \"retry_head\"\n  /\\ UNCHANGED <<scenario, reservation, providerOpen, usage, recoveryValid, lostAck, acceptedEnd, report>>\n\nCompleteEvaluation ==\n  /\\ phase \\in {\"evaluating\", \"evaluating_retry\"}\n  /\\ phase' = \"reported\"\n  /\\ report' = TRUE\n  /\\ UNCHANGED <<scenario, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd>>\n\nEvaluationFails ==\n  /\\ phase = \"evaluating\"\n  /\\ phase' = \"retry_ready\"\n  /\\ UNCHANGED <<scenario, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>\n\nRetryEvaluation ==\n  /\\ phase = \"retry_ready\" /\\ capability = \"retry_head\"\n  /\\ phase' = \"evaluating_retry\"\n  /\\ capability' = \"report_head\"\n  /\\ UNCHANGED <<scenario, reservation, providerOpen, usage, recoveryValid, lostAck, acceptedEnd, report>>\n\nNext == End \\/ ForceCutoff \\/ UsageArrives \\/ Settle \\/ StuckReservation \\/ ResolveStuck \\/ LoseAcknowledgement \\/ RecoverHead \\/ RequestEvaluation \\/ CompleteEvaluation \\/ EvaluationFails \\/ RetryEvaluation\n\n\\* verifies INV-4\nNoProviderUsageAfterTermination ==\n  phase \\in {\"ended\", \"settled\", \"evaluating\", \"evaluating_retry\", \"retry_ready\", \"reported\"} => providerOpen = FALSE\n\n\\* verifies INV-5\nEvaluationRequiresSettlement ==\n  phase \\in {\"evaluating\", \"evaluating_retry\", \"retry_ready\", \"reported\"} => reservation \\in {\"settled\", \"released\"}\n\n\\* verifies INV-7\nRecoveryIsSeparateFromConsumedProducerCapability ==\n  lostAck => recoveryValid /\\ capability = \"evaluation_head\" /\\ phase \\in {\"ended\", \"settled\"}\n\n\\* verifies INV-6\nNominalAcceptedEndReportReachable ==\n  scenario = \"nominal\" => <>(phase = \"reported\" /\\ report = TRUE /\\ acceptedEnd = TRUE /\\ usage = \"trusted\" /\\ reservation \\in {\"settled\", \"released\"})\n\nSpec ==\n  Init /\\ [][Next]_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>> /\\\n  WF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(End) /\\\n  WF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(ForceCutoff) /\\\n  WF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(UsageArrives) /\\\n  WF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(Settle) /\\\n  WF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(ResolveStuck) /\\\n  SF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(RecoverHead) /\\\n  SF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(RequestEvaluation) /\\\n  SF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(CompleteEvaluation) /\\\n  WF_<<scenario, phase, reservation, providerOpen, usage, capability, recoveryValid, lostAck, acceptedEnd, report>>(RetryEvaluation)\n====","cfg":"CONSTANTS\n  MaxSpend = 2\nSPECIFICATION Spec\nINVARIANT NoProviderUsageAfterTermination\nINVARIANT EvaluationRequiresSettlement\nINVARIANT RecoveryIsSeparateFromConsumedProducerCapability\nPROPERTY NominalAcceptedEndReportReachable\nCHECK_DEADLOCK FALSE"}},{"name":"Server-Controlled Realtime Relay","formal":"none","justification":"The relay is a protocol adapter whose ordering-sensitive authorization and cutoff state are owned and formally modeled by Session Authority and Browser Media components."},{"name":"Evidence and Evaluation Service","formal":"required","invariants":["INV-8","INV-9"],"spec":{"module":"RehearsalEvidenceEvaluation","tla":"---- MODULE RehearsalEvidenceEvaluation ----\nVARIABLES evidenceKind, evidenceSession, sourceAvailable, transmitted, requestedDimension, reportAccepted, acceptedEvidenceValid, reportDimension\n\nInit ==\n  /\\ evidenceKind \\in {\"statement\", \"event\", \"visual\"}\n  /\\ evidenceSession \\in {\"same\", \"other\"}\n  /\\ sourceAvailable \\in BOOLEAN\n  /\\ transmitted \\in BOOLEAN\n  /\\ requestedDimension \\in {\"none\", \"coaching\", \"protected\"}\n  /\\ reportAccepted = FALSE\n  /\\ acceptedEvidenceValid = FALSE\n  /\\ reportDimension = \"none\"\n\nValidEvidence ==\n  /\\ evidenceSession = \"same\"\n  /\\ sourceAvailable = TRUE\n  /\\ (evidenceKind \\in {\"statement\", \"event\"} \\/ transmitted = TRUE)\n\nRecordValidStatement ==\n  /\\ evidenceKind' = \"statement\"\n  /\\ evidenceSession' = \"same\"\n  /\\ sourceAvailable' = TRUE\n  /\\ transmitted' = FALSE\n  /\\ UNCHANGED <<requestedDimension, reportAccepted, acceptedEvidenceValid, reportDimension>>\n\nRecordValidEvent ==\n  /\\ evidenceKind' = \"event\"\n  /\\ evidenceSession' = \"same\"\n  /\\ sourceAvailable' = TRUE\n  /\\ transmitted' = FALSE\n  /\\ UNCHANGED <<requestedDimension, reportAccepted, acceptedEvidenceValid, reportDimension>>\n\nRecordValidVisualEvidence ==\n  /\\ evidenceKind' = \"visual\"\n  /\\ evidenceSession' = \"same\"\n  /\\ sourceAvailable' = TRUE\n  /\\ transmitted' = TRUE\n  /\\ UNCHANGED <<requestedDimension, reportAccepted, acceptedEvidenceValid, reportDimension>>\n\nRecordInvalidEvidence ==\n  /\\ evidenceKind' \\in {\"statement\", \"event\", \"visual\"}\n  /\\ evidenceSession' = \"other\"\n  /\\ sourceAvailable' = FALSE\n  /\\ transmitted' = FALSE\n  /\\ UNCHANGED <<requestedDimension, reportAccepted, acceptedEvidenceValid, reportDimension>>\n\nGenerateValidReport ==\n  /\\ ValidEvidence\n  /\\ requestedDimension = \"coaching\"\n  /\\ reportAccepted' = TRUE\n  /\\ acceptedEvidenceValid' = TRUE\n  /\\ reportDimension' = \"coaching\"\n  /\\ UNCHANGED <<evidenceKind, evidenceSession, sourceAvailable, transmitted, requestedDimension>>\n\nAttemptInvalidReport ==\n  /\\ ~ValidEvidence\n  /\\ reportAccepted' = FALSE\n  /\\ acceptedEvidenceValid' = FALSE\n  /\\ reportDimension' = \"none\"\n  /\\ UNCHANGED <<evidenceKind, evidenceSession, sourceAvailable, transmitted, requestedDimension>>\n\nAttemptProtectedScore ==\n  /\\ requestedDimension = \"protected\"\n  /\\ reportAccepted' = FALSE\n  /\\ acceptedEvidenceValid' = FALSE\n  /\\ reportDimension' = \"none\"\n  /\\ UNCHANGED <<evidenceKind, evidenceSession, sourceAvailable, transmitted, requestedDimension>>\n\nNext == RecordValidStatement \\/ RecordValidEvent \\/ RecordValidVisualEvidence \\/ RecordInvalidEvidence \\/ GenerateValidReport \\/ AttemptInvalidReport \\/ AttemptProtectedScore\n\n\\* verifies INV-8\nAcceptedReportsHaveRecordedEvidence ==\n  reportAccepted => acceptedEvidenceValid\n\n\\* verifies INV-9\nNoProtectedTraitScoring ==\n  (requestedDimension = \"protected\" => ~reportAccepted /\\ reportDimension = \"none\") /\\\n  reportDimension \\in {\"none\", \"coaching\"}\n\nSpec == Init /\\ [][Next]_<<evidenceKind, evidenceSession, sourceAvailable, transmitted, requestedDimension, reportAccepted, acceptedEvidenceValid, reportDimension>>\n====","cfg":"SPECIFICATION Spec\nINVARIANT AcceptedReportsHaveRecordedEvidence\nINVARIANT NoProtectedTraitScoring\nCHECK_DEADLOCK FALSE"}},{"name":"Participant Experience","formal":"none","justification":"The UI renders server-authoritative snapshots and browser source events; the authorization and ordering-sensitive rules are modeled in the Provider, Media, and Session components."},{"name":"Privacy and Retention Store","formal":"none","justification":"Retention is enforced through bounded expiry jobs and persistence constraints without concurrent protocol ownership; deterministic integration tests verify expiry and prohibited raw-media persistence."},{"name":"Operational Validation Tooling","formal":"none","justification":"This component executes committed dry-run/mock probes and validates static evidence records; it owns no concurrent runtime session state."}]}
```

```verdict
REPORT
```