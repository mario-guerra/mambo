# Architecture Specification — Rehearsal v4 (MAMBO-E-03)

Budget envelope: $2.00 USD

> Planning-run spend ceiling metadata only. It does not replace the epic’s product budgets: $140 USD overall Rehearsal v4 bound, feature-session sub-envelope at most $75 USD and never more than the remaining overall balance, conservative reconciliation of prior v4 spend, and explicit operator ratification of the feature plan and remaining budget before dispatch. This specification authorizes no dispatch and no run start.
>
> Authority: the pinned epic brief is the binding product authority. The clean-room and forbidden-context rule remains binding for all downstream work.

---

## Component Boundaries

The product root is `products/video-call-evaluation-v4/`. The only factory-side change is command registration at `config/test-commands.v2.toml`. Components preserve the epic’s three capability boundaries and one-way authority: provider verification produces readiness; media/session/relay consumes readiness without reinterpretation and produces session-bound evidence handoff metadata; evaluation/retention/observability/validation consumes settled evidence without inventing lifecycle or source state.

### C0 — Foundation and Command Registry

**Ownership:** factory integration only. Creates the greenfield product scaffold, build/test/lint scripts, deterministic dependency-install script, and the command-registry entries. Commits live-repository integration findings.

**Boundary:** no product behavior. It may inspect shared tooling, workspace conventions, and `config/test-commands.v2.toml` only for integration; those contracts cannot add, remove, or reinterpret product behavior.

### C1 — Observability and Redaction Primitives

**Ownership:** allowlist-only structured logger, prohibited-field guard, metric registry, injectable deterministic clock, failure-class enum, and retention timestamp types.

**Boundary:** no session authority, no provider verification, no media or evaluation logic. Every other component consumes these primitives; no component may bypass the allowlist guard.

### C2 — Provider Verification Capability

**Ownership:** provider fact records with primary-source links and access dates; attestation/deployed-configuration verification; organization/project/model/transport binding checks; privacy posture; issue-time future skew; maximum attestation age; expiry and remaining-freshness checks; revocation; canonical `capturePermitted` polarity; readiness recheck and invalidation.

**Boundary:** owns no browser media, no session lifecycle, no spend or settlement authority. It returns a decision; it never requests permission or starts capture.

### C3 — Session Authority and Lifecycle Capability

**Ownership:** server-owned in-memory session repository; session admission and exact dollar reservation in integer cents; supported durations and spend caps; phase state machine; single-use hashed capability chain with successor issuance; session-event records; statement-summary approval mutations; evaluation attempt state (finite two-retry count); read-only non-consuming recovery cookie authority and separately read-only non-consuming snapshot credential; rate limiting; authenticated snapshots and reconciliation; process-loss safe end; evaluation-authorization prerequisite checks.

**Boundary:** consumes readiness decisions without reinterpreting them. Owns no provider transport, no usage normalization, no report meaning.

### C4 — Provider Transport, Relay, Usage, and Settlement Capability

**Ownership:** server-owned provider transport adapter; server-owned interviewer conversation driver (the only permitted channel for the interviewer model conversation and the server-side evaluation model invocation, because the dependency policy permits no separate AI SDK and the browser must hold no provider authority); production-only adapter selection with explicit non-production test adapter; server-mediated interviewer-audio delivery to the browser over the authenticated session channel; relay envelope admission by authenticated session, current generation, active source, and active lifecycle phase; bounded visual sampling guard; buffer clear; server-observed supported usage ingestion; tariff-dated integer-cent ledger; per-charge upward rounding; attributable in-flight spend; warning and cutoff evaluation; ending → settling → settled/released/blocked transitions; evaluation settlement gate.

**Boundary:** does not validate report meaning or protected-dimension safety. Produces evidence handoff metadata without inventing evidence validity. It never approves statement summaries; approval is a C3 mutation. It never scores evaluation output; scoring/validation is C7.

### C5 — Evidence Validity Capability

**Ownership:** session-scoped evidence records of the three permitted kinds: approved redacted statement summary tied to a session event (created only from a candidate approved by a C3 mutation); lifecycle/interview event with server time and source state; transiently derived visual observation tied to proof of authorized transmission. Source-specific validity predicates, same-session ownership, expiry, rejection classes.

**Boundary:** consumes settlement/session/source handoff metadata; does not reinterpret lifecycle state and does not render the report.

### C6 — Media Capture and Participant Session UI

**Ownership:** disclosure-before-capture setup view; independent microphone/camera/screen selection and source-state rendering; genuine enabled activation path; browser capture adapter; audio interviewer playback through the server-mediated session channel; authorization-generation capture and atomic post-resolution revalidation; stale-track disposal; stop/cleanup triggers; bounded sampling while source is eligible; 15-second authenticated snapshot reconciliation; setup, active interview, warning, cutoff, safe end, recovery, and source-failure views.

**Boundary:** consumes readiness decisions and session snapshots without reinterpreting them. Does not own report/evaluation state. Does not expose provider authority.

### C7 — Evaluation, Report, and Report UI

**Ownership:** evaluation prerequisite gate (settled or released + valid current successor); evaluation model invocation through the C4 server-owned transport adapter with server-observed evaluation usage recorded post-settlement; truthful evaluation failure; finite two-retry maximum without expiry extension; report construction and validation; every substantive item grounded in same-session evidence with item kind `observation | coaching | next_action`; protected-dimension and identity-proxy rejection; optional-context absence as limitation only; report view with strengths, opportunities, next actions, limitations, evidence links, fairness boundary, and rehearsal-only disclaimer; evaluation failure/retry and expired-report views.

**Boundary:** consumes evidence validity and settlement authority; never invents source, lifecycle, or validity state.

### C8 — Retention, Expiry, and Cross-Cutting Hardening

**Ownership:** deterministic expiry jobs for 24-hour report/evidence records and 90-day redacted operational/usage/reservation/settlement/audit records; retry-safe idempotent expiry; verification of allowlist logging, prohibited-field rejection, no raw-media persistence path, required metrics, retention classification, and expiry behavior across lifecycle, relay, and evaluation.

**Boundary:** consumes existing record schemas; does not alter lifecycle or evidence meaning.

### C9 — Validation Tooling and Pending Live Artifacts

**Ownership:** credential-free dry-run probes with mocked provider/browser boundaries; non-dry-run probes that fail before network or capture when configuration is absent; operator runbook and checklist; strict JSON Schema for live outcomes; pending template and conforming pending example; positive/negative schema validation commands; documentation distinguishing deterministic merge evidence, pending live work, and later committed live outcomes.

**Boundary:** merge artifacts stay pending and credential-free. It never claims live execution and never commits completed live outcomes at merge.

---

## Contracts

All state-changing lifecycle actions are atomic, single-use, hash-backed, and successor-producing. Raw media, frame bytes, unredacted transcript/topic/report/evidence text, provider credentials, signing material, session secrets, capability values or hashes, recovery values, cookies, attestation bodies/signatures, and direct participant identifiers are prohibited from structured logs.

### Shared Enums and Types

```ts
type DurationMinutes = 5 | 10 | 15;           // default 10
type SpendCapDollars = 1 | 2 | 3 | 4 | 5;     // default 3
type SourceKind = 'microphone' | 'camera' | 'screen';
type SourceState =
  | 'not_requested' | 'requesting' | 'active' | 'denied'
  | 'ended' | 'unavailable' | 'blocked';
type SessionPhase =
  | 'setup' | 'active' | 'ending' | 'settling'
  | 'settled' | 'released' | 'blocked' | 'expired';
type SettlementState = 'unsettled' | 'settled' | 'released' | 'blocked';
type Saving = { currency: 'USD'; cents: number }; // internal only; UI renders dollars
type UsageModality = 'audio' | 'camera_visual' | 'screen_visual' | 'evaluation';
// 'evaluation' is enabled only when the committed provider fact record verifies
// server-observed, tariff-dated evaluation usage (see Usage contract).
```

Participant-facing views render spend and limits in dollars. Internal accounting uses integer cents and is never rendered as cents.

### Readiness Contract

`POST /api/readiness`

Request:
```ts
type ReadinessRequest = {
  durationMinutes: DurationMinutes;
  bindingClaim: { orgId: string; projectId: string; modelId: string; transport: string };
  providerAttestation: string; // untrusted opaque input
};
```

Response:
```ts
type ReadinessRejection =
  | 'malformed_input' | 'bad_signature' | 'binding_mismatch'
  | 'unsupported_capability' | 'unverifiable_configuration'
  | 'privacy_posture_rejected' | 'issue_time_too_future'
  | 'attestation_too_old' | 'expires_in_operating_window'
  | 'revoked' | 'insufficient_remaining_freshness';

type ReadinessDecision = {
  decisionId: string;
  capturePermitted: boolean;        // canonical polarity
  supported: boolean;
  rejection?: ReadinessRejection;
  evaluatedAtServer: string;        // server clock only
  expiresAtServer: string;
  operatingWindowSeconds: number;   // duration + 300s settlement grace
  bindingFingerprint: string;
};
```

`capturePermitted === true` only when `supported` is true, every predicate passes, remaining freshness covers selected duration plus 300 seconds, future skew is at most 300 seconds, attestation age is at most 86,400 seconds, and no revocation applies. Server time is authoritative.

Readiness recheck is server-internal during active relay/snapshot checks; invalidation revokes capture and relay authority before further input.

### Session and Capability Contract

`POST /api/sessions`

Request:
```ts
type CreateSessionRequest = {
  readinessDecisionId: string;
  durationMinutes: DurationMinutes;
  spendCapDollars: SpendCapDollars;
  topic: string;                    // never logged
  preset?: string;
  selectedSources: { camera: boolean; screen: boolean }; // microphone always required
};
```

Response sets a `Secure; HttpOnly; SameSite=Strict` recovery cookie and a separate `Secure; HttpOnly; SameSite=Strict` snapshot cookie accepted only by read-only session routes (snapshot, report, evidence links) — never by mutation or recovery routes — and returns:
```ts
type SessionAdmission = {
  sessionId: string;                // opaque correlation ID
  phase: 'setup';
  authorizationGeneration: number;
  capability: string;               // returned once; server stores only hash
  reservationCents: number;         // exactly spendCapDollars * 100
  limits: { durationMinutes: DurationMinutes; spendCapCents: number; spendCapDollars: SpendCapDollars };
  expiresAtServer: string;
};
```

`POST /api/sessions/{sessionId}/mutations`

Request:
```ts
type MutationRequest = {
  capability: string;
  action: 'start' | 'end' | 'approve_summary' | 'submit_evaluation' | 'retry_evaluation';
  payload?: { candidateSummaryId: string }; // required only for approve_summary
};
```
Each accepted mutation atomically consumes one current capability, stores only its hash, applies the mutation, and returns one successor plus authoritative snapshot. Reuse, cross-session use, expiry, revocation, malformed capability, or wrong phase fails closed. `approve_summary` marks one server-redacted candidate summary approved; unapproved candidates are never evidence.

`GET /api/sessions/{sessionId}/snapshot` (authenticated by the read-only snapshot cookie; non-consuming)

Returns authoritative phase, generation, limits, elapsed seconds, trusted accrued cents, attributable in-flight cents, warning state, cutoff state, reservation state, settlement state, readiness state, evaluation state with `retryCount: 0 | 1 | 2`, and source eligibility metadata. Browser clocks and client-supplied usage are never inputs.

`POST /api/sessions/{sessionId}/recovery` (recovery cookie)

Read-only, non-consuming, rate-limited, session-bound. Returns current authoritative phase and current capability-chain head, or a truthful `non_recoverable_session` result after process loss. It never accepts a consumed producer capability and never repeats a mutation.

Warning/cutoff predicates are exact integer comparisons:

- Time warning: `5 * elapsedSeconds >= 4 * durationMinutes * 60`.
- Spend warning: `5 * (trustedAccruedCents + attributableInFlightCents) >= 4 * spendCapCents`.
- Reservation alone never triggers warning.
- Cutoff: `elapsedSeconds >= durationMinutes * 60` or `(trustedAccruedCents + attributableInFlightCents) >= spendCapCents`.

### Provider Adapter and Relay Contract

```ts
interface ProviderAdapter {
  start(input: { sessionId: string; readinessDecisionId: string }): Promise<void>;
  send(envelope: RelayEnvelope): Promise<void>;
  end(input: { sessionId: string; reason: 'participant' | 'cutoff' | 'failure' }): Promise<void>;
  onUsage(handler: (event: ProviderUsageEvent) => void): void;
  onInterviewerAudio(handler: (chunk: unknown) => void): void;       // delivered only via the server-mediated authenticated session channel
  onStatementCandidate(handler: (candidate: { sessionEventId: string; transcriptFragment: unknown }) => void): void;
  invokeEvaluation(input: { sessionId: string; evaluationAttempt: 0 | 1 | 2; evidenceIds: string[] }): Promise<{ output: unknown; usage: ProviderUsageEvent[] }>;
}
```

Production selection can select only the production adapter; test selection requires an explicit non-production adapter. Production construction is exercised with mocked transport. Browser code receives no provider API key, session secret, signing secret, or reusable provider authority.

**Conversation and evaluation channel.** Because the dependency policy permits no separate AI SDK and the browser must hold no provider authority, the only permitted channel for the interviewer model conversation and the server-side evaluation model invocation is the verified server-owned provider transport. The conversation driver forwards admitted envelopes and delivers interviewer audio and statement candidates to the browser only through server-mediated paths; candidates are redacted server-side (prohibited-field guard, F1) before display. Unredacted transcript fragments are transient and never logged or persisted. `invokeEvaluation` is callable only by C7 after settlement/release; its usage events are server-observed and recorded post-settlement. The driver stops on every authority-loss condition (INV-04).

`POST /api/sessions/{sessionId}/relay`

```ts
type RelayEnvelope =
  | { sessionId: string; generation: number; source: 'microphone'; kind: 'audio'; payload: unknown; sequence: number }
  | { sessionId: string; generation: number; source: 'camera' | 'screen'; kind: 'visual_sample'; payload: unknown; sequence: number };

type RelayDecision =
  | { admitted: true; transmissionProofId: string }
  | { admitted: false; reason: 'inactive' | 'stale_generation' | 'source_not_eligible' | 'unsupported' | 'unauthorized' };
```
Relay accepts only active authenticated sessions at the current generation. Visual sampling omits disabled, ended, unavailable, expired, stale, unauthorized, or unsent sources. Buffers clear after send or discard.

### Usage, Ledger, and Settlement Contract

```ts
type ProviderUsageEvent = {
  providerEventId: string;
  sessionId: string;
  modality: UsageModality;
  tariffId: string;
  tariffEffectiveDate: string;
  quantityFraction: { numerator: number; denominator: number };
  unit: string;
};

type LedgerEntry = {
  entryId: string;
  sessionId: string;
  modality: UsageModality;
  tariffId: string;
  tariffEffectiveDate: string;
  quantityFraction: { numerator: number; denominator: number };
  chargeCents: number; // rounded upward independently per charge
};
```
Missing, malformed, unsupported, or unattributable usage leaves the reservation `unsettled` and blocks evaluation. Ending/cutoff transitions through `ending` → `settling`; settlement or eligible release must complete before evaluation authorization.

**Attributable in-flight spend.** For each admitted relay envelope, the server computes a pending charge in integer cents as the ceiling of the tariff-dated fractional quantity observed for that envelope, using server time and server-side observation only — never browser-supplied quantities. Attributable in-flight cents is the sum of pending envelope charges not yet superseded by a committed provider usage ledger entry. When a provider usage event commits ledger entries covering those envelopes, the corresponding pending charges are removed in the same step, so a charge is never counted twice. Pending charges are not ledger entries and are discarded rather than estimated if reconciliation fails; unreconciled pending charges at settlement time prevent trusted settlement and block evaluation.

**Evaluation usage.** Evaluation model invocation produces server-observed usage events recorded as tariff-dated ledger entries with per-charge upward rounding under the `'evaluation'` modality. Because settlement or release must complete before evaluation authorization, evaluation charges are committed after the reservation has closed and never reopen it; the three-attempt maximum (initial + two retries) bounds evaluation spend, and evaluation spend counts toward program-level spend under the $140 overall bound. Missing or malformed evaluation usage yields a truthful evaluation failure and never a success label. If the committed provider fact record cannot verify server-observed, tariff-dated evaluation usage, evaluation remains disabled and the affected feature parks/escalates (AC-27).

### Evidence and Report Contract

```ts
type SessionEvent = {
  sessionEventId: string;
  sessionId: string;
  eventName: string;
  serverTime: string;
  sourceState?: SourceState;
  actor: 'server' | 'participant';
};

type CandidateSummary = {
  candidateSummaryId: string;
  sessionId: string;
  sessionEventId: string;
  redactedSummary: string;   // server-redacted; never logged
  createdAtServer: string;
  approval: 'pending' | 'approved';
};

type EvidenceRecord =
  | {
      evidenceId: string; sessionId: string; kind: 'statement_summary';
      sessionEventId: string; redactedSummary: string;
      sourceState: SourceState; createdAtServer: string; expiresAtServer: string;
    }
  | {
      evidenceId: string; sessionId: string; kind: 'event';
      eventName: string; serverTime: string; sourceState: SourceState;
      createdAtServer: string; expiresAtServer: string;
    }
  | {
      evidenceId: string; sessionId: string; kind: 'visual_observation';
      source: 'camera' | 'screen'; transmissionProofId: string;
      authorizedAtServer: string; transmittedAtServer: string;
      sourceState: SourceState; observation: string;
      createdAtServer: string; expiresAtServer: string;
    };

type ReportItem = {
  itemId: string;
  kind: 'observation' | 'coaching' | 'next_action';
  claim: string;
  evidenceIds: string[]; // non-empty, valid, same-session
};

type Report = {
  reportId: string;
  sessionId: string;
  strengths: ReportItem[];
  opportunities: ReportItem[];
  nextActions: ReportItem[];
  limitations: string[];
  evidenceLinks: Array<{ evidenceId: string; href: string }>;
  fairnessBoundary: string;
  rehearsalOnlyDisclaimer: string;
  createdAtServer: string;
  expiresAtServer: string; // <= 24 hours after creation
};
```

Visual evidence validity requires current source authorization at transmission, actual transmission proof, availability, and session ownership. Statement and event evidence use their own rules. Statement-summary evidence is created only from a candidate summary approved via the `approve_summary` mutation; unapproved candidates are never evidence, and pending candidates are transient (not retained as records — an approved candidate becomes a `statement_summary` record with `expiresAtServer <= 24 hours`). Session events are redacted operational records (≤ 90 days) and carry no transcript text. Cross-session, malformed, unavailable, unsupported, expired, or ungrounded evidence is rejected. Report retrieval is session-bound and cannot extend capability or retention expiry; report and evidence-link retrieval use the read-only snapshot credential. `GET /api/sessions/{sessionId}/report` and evidence-link routes return truthful `expired` state when expired. Evaluation attempt/retry state lives in session authority (snapshot `evaluation` state), never on the report.

### Structured Log and Metric Contract

```ts
type AllowedLogFields = {
  eventName: string;
  sessionCorrelationId?: string; // opaque
  serverTimestamp: string;
  phase?: SessionPhase;
  readinessState?: string;
  sourceState?: SourceState;
  limitState?: 'ok' | 'warning' | 'cutoff';
  reservationState?: string;
  settlementState?: SettlementState;
  outcome?: string;
  tariffId?: string;
  latencyBucket?: string;
  retryCount?: number;
  failureClass?: string; // redacted
};
```
Required metrics include readiness blocks, capture-before-readiness rejections, active sessions, cutoffs, stale-acquisition disposal, stuck reservations, settlement latency, recovery outcomes, relay termination, evaluation retries, invalid evidence, redaction rejection, and retention expiry.

---

## Data Flows

### Flow 1 — Setup, Readiness, Admission, and Genuine Activation

```text
Participant        Web UI              Provider Verification       Session Authority
    │                 │                        │                          │
    │ select topic,   │                        │                          │
    │ preset, 5/10/15,│                        │                          │
    │ $1-$5, sources  │                        │                          │
    │────────────────>│                        │                          │
    │                 │ POST /api/readiness    │                          │
    │                 │ duration + binding     │                          │
    │                 │───────────────────────>│                          │
    │                 │                        │ validate signature,      │
    │                 │                        │ binding, privacy, skew,  │
    │                 │                        │ age, expiry, revocation, │
    │                 │                        │ duration+300s freshness  │
    │                 │<───────────────────────│                          │
    │                 │ decision.capturePermitted?                        │
    │                 │                        │                          │
    │                 │ [false] controls disabled; no permission prompt; │
    │                 │         truthful blocked state; STOP             │
    │                 │                        │                          │
    │                 │ [true] render disclosure before enabled controls │
    │                 │ POST /api/sessions     │                          │
    │                 │ decision + bounds + sources                       │
    │                 │──────────────────────────────────────────────────>│
    │                 │                        │       validate fresh bound
    │                 │                        │       non-revoked decision
    │                 │                        │       create reservation
    │                 │                        │       setup phase, cookie
    │                 │<──────────────────────────────────────────────────│
    │                 │                        │       capability head    │
    │                 │                        │                          │
    │ genuine enabled │ snapshot generation g; invoke browser capture API │
    │ action (trusted)│                        │                          │
    │────────────────>│                        │                          │
    │                 │ browser promise resolves delayed                  │
    │                 │ atomic revalidation: generation current, readiness│
    │                 │ valid, session auth valid, selection current,    │
    │                 │ phase allows capture                              │
    │                 │                        │                          │
    │                 │ [invalid] stop all returned tracks immediately;  │
    │                 │           never active, rendered, sampled, or    │
    │                 │           relay-eligible; source = blocked       │
    │                 │                        │                          │
    │                 │ [valid] source state active                      │
    │                 │ mutation start(capability)                       │
    │                 │──────────────────────────────────────────────────>│
    │                 │                        │ recheck fresh readiness  │
    │                 │                        │<─────────────────────────│
    │                 │                        │                          │
    │                 │ [not fresh/revoked/failure] block, stop tracks,  │
    │                 │                             no relay admission    │
    │                 │                        │                          │
    │                 │ [ok] phase active + successor capability         │
    │                 │<──────────────────────────────────────────────────│
```

Failure paths: permission denial renders `denied`; unavailable device renders `unavailable`; unsupported/provider block renders `blocked`; stale post-resolution acquisition stops every returned track before activation, rendering, sampling, or relay.

### Flow 2 — Active Relay, Usage, Warning, Cutoff, and Safe End

```text
Web UI             Relay Guard            Provider Adapter        Ledger/Evaluator       Session Authority
   │                   │                        │                       │                     │
   │ relay envelope    │                        │                       │                     │
   │ (session, gen,    │                        │                       │                     │
   │  source, payload) │                        │                       │                     │
   │──────────────────>│                        │                       │                     │
   │                   │ admit only active,     │                       │                     │
   │                   │ current generation,    │                       │                     │
   │                   │ eligible source        │                       │                     │
   │                   │───────────────────────>│ conversation driver   │                     │
   │                   │                        │ forwards envelope;    │                     │
   │<──────────────────────────────────────────│ interviewer audio and │                     │
   │   server-mediated session channel only    │ statement candidates  │                     │
   │                   │                        │ (candidates redacted  │                     │
   │                   │                        │  before display)      │                     │
   │                   │                        │ server-observed usage │                     │
   │                   │                        │ events                │                     │
   │                   │                        │──────────────────────>│                     │
   │                   │                        │                       │ normalize to        │
   │                   │                        │                       │ tariff-dated cents; │
   │                   │                        │                       │ ceil each charge    │
   │                   │                        │                       │ independently       │
   │                   │                        │                       │                     │
   │                   │                        │                       │ warning predicate   │
   │                   │                        │                       │ cutoff predicate    │
   │                   │                        │                       │                     │
   │                   │                        │ [missing/malformed/   │                     │
   │                   │                        │  unsupported usage]   │                     │
   │                   │                        │ reservation unsettled │                     │
   │                   │                        │ evaluation blocked    │                     │
   │                   │                        │                       │                     │
   │                   │                        │ [80% time or trusted  │                     │
   │                   │                        │  accrued + in-flight] │                     │
   │                   │                        │ warning visible/      │                     │
   │                   │                        │ announced             │                     │
   │                   │                        │                       │                     │
   │                   │                        │ [cutoff] revoke relay │                     │
   │                   │                        │ authority; stop       │                     │
   │                   │                        │ capture; ending       │                     │
   │                   │                        │──────────────────────────────────────────>│
   │                   │                        │                       │                     │
   │                   │                        │ settle or release;    │                     │
   │                   │                        │ expose settlement     │                     │
   │                   │                        │ state before eval     │                     │
```

End conditions — participant end, cutoff, authorization loss, readiness invalidation, or terminal connection failure — stop relay and capture before settlement. Invalid envelopes are dropped; buffers are cleared after send or discard. Reconciliation snapshot within 15 seconds stops invalid tracks before further relay input.

### Flow 3 — Recovery, Evaluation, Report, and Expiry

```text
Web UI              Recovery Authority       Settlement Gate        Evidence Validator       Evaluation/Report
   │                      │                        │                       │                       │
   │ ambiguous ack        │                        │                       │                       │
   │ recovery + cookie    │                        │                       │                       │
   │─────────────────────>│ read-only, non-        │                       │                       │
   │                      │ consuming, rate-limited│                       │                       │
   │ phase + chain head   │                        │                       │                       │
   │<─────────────────────│                        │                       │                       │
   │ [process loss] truthful non-recoverable session; do not fabricate continuity              │
   │ [normal] do not resend consumed mutation          │                       │                       │
   │                      │                        │                       │                       │
   │ approve_summary      │ single-use capability  │                       │                       │
   │ (per candidate)      │ + successor; approved  │                       │                       │
   │─────────────────────>│ candidates only become │                       │                       │
   │                      │ statement evidence     │                       │                       │
   │                      │                        │                       │                       │
   │ submit_evaluation    │ settled or released +  │                       │                       │
   │ current successor    │ valid current successor│                       │                       │
   │──────────────────────────────────────────────>│                       │                       │
   │                      │                        │ validate prerequisites│                       │
   │                      │                        │──────────────────────>│                       │
   │                      │                        │                       │ validate same-session │
   │                      │                        │                       │ source-specific       │
   │                      │                        │                       │ evidence              │
   │                      │                        │                       │──────────────────────>│
   │                      │                        │                       │                       │
   │                      │                        │ [unsettled/invalid prerequisite]       │
   │                      │                        │ deny evaluation; truthful blocked state│
   │                      │                        │                       │                       │
   │                      │                        │ [valid] evaluation invokes server-owned│
   │                      │                        │ transport adapter; usage recorded post-│
   │                      │                        │ settlement; missing usage -> truthful  │
   │                      │                        │ failure                                │
   │                      │                        │                       │                       │
   │                      │                        │ [valid] evaluation failure -> truthful │
   │                      │                        │ retry count <= 2; excess blocked;      │
   │                      │                        │ expiry unchanged                       │
   │                      │                        │                       │                       │
   │report with strengths, opportunities, next actions, limitations, evidence links,             │
   │fairness boundary, rehearsal-only disclaimer; protected-dimension guard rejects              │
   │identity proxies, appearance/accent judgments, socioeconomic signals, optional-context absence│
   │<────────────────────────────────────────────────────────────────────────────────────────────│
   │                      │                        │                       │                       │
   │ expiry job: reports/evidence <= 24h; redacted operational/usage/reservation/settlement/audit │
   │ records <= 90 days. Retrieval and retry never extend expiry.                                │
```

---

## Risks

1. **Provider facts may not verify required capability (high).** The epic leaves provider identity to primary-source fact verification, which the implementation must commit under `products/video-call-evaluation-v4/docs/`. If required capability, attestation/deployed-configuration facts, transport, usage semantics, tariff dates, revocation, or privacy posture cannot be verified — including whether the verified transport carries the interviewer conversation and the server-side evaluation model invocation within the dependency policy (no AI SDK permitted) and whether evaluation usage is server-observed and tariff-dated — the affected capability stays disabled and the required path parks/escalates. No permissive fallback.
2. **Provider transport dependency may exceed the stated dependency policy (medium-high).** A WebSocket/provider-protocol package is permitted only when verified transport requires it for the interview conversation and the server-side evaluation invocation. If it does, the ticket must record the verified basis; any other dependency requires escalation and explicit operator approval, and if evaluation cannot run within policy, evaluation parks rather than introducing a dependency.
3. **Shared repository tooling is not observable from the planning inputs (high for first ticket).** `config/test-commands.v2.toml` format, workspace/package conventions, build infrastructure, `products/` root state, and `.lockedfiles` protection status are unverified. The first implementation member must commit `docs/reports/foundation-verified-facts.md` with `file:line` evidence and implement against it. If the registry or a required path is locked or conflicts with the epic, park/escalate rather than bypass.
4. **Genuine-versus-synthetic browser activation cannot be proven by unit stubs alone (high).** Tests must exercise real browser routes and components with real trusted events; synthetic programmatic activation must be rejected. Mocked device boundaries are allowed, but the activation distinction must remain deterministic and credential-free.
5. **Capability-chain atomicity under concurrency (high).** Consumption, mutation, successor issuance, revocation, and recovery must be atomic with no interleaving await between check and commit. Deterministic concurrency tests must cover competing mutations, reuse, cross-session use, concurrent recovery, recovery expiry, lost acknowledgements, and process loss.
6. **Delayed asynchronous media resolution races (high).** Every authority change—selection, readiness, session authority, lifecycle, source end, navigation—can resolve after a browser API call. Generation revalidation must stop all returned tracks before activation, rendering, sampling, or relay.
7. **In-memory authority versus process loss (medium-high).** Process loss ends affected sessions safely and yields a truthful non-recoverable message. Reports/evidence/operational records must still obey expiry; no continuity may be fabricated from provider connections, logs, or browser state.
8. **Precision and rounding drift in spend accounting (medium).** Every provider charge and modality ledger entry is rounded upward independently to integer cents; summing fractional entries before rounding is forbidden. Warning excludes reservation and includes only trusted accrued plus attributable in-flight spend. Integer predicate tests are mandatory.
9. **Evidence grounding and fairness bypass (high).** Report items without valid same-session evidence or with prohibited-dimension reasoning must be rejected. Optional camera/screen absence must be a limitation only, never a negative signal.
10. **Retention and redaction leakage (high).** Raw media, frame bytes, unredacted transcript/topic/report/evidence text, credentials, capability hashes/values, cookies, recovery values, and attestation material must have no persistence schema or log path. Expiry jobs must be idempotent and retry-safe.
11. **Validation truthfulness (medium).** Merge artifacts must remain clearly pending; dry-run probes pass without credentials/hardware; non-dry-run probes fail before network or capture when configuration is absent; live success exists only in a later committed outcome record.
12. **Program and budget gate outside ticket scope (program-level).** Prior v4 spend must be reconciled conservatively and the $140 overall bound plus per-session $75 sub-envelope must be enforceable. Planning cannot establish that from the provided inputs. This is an operator/program ratification gate before dispatch, not a sub-ticket deliverable; if unreconciled or unenforceable, the epic requires stop and escalation.

**Phase-0 verification status and discharge plan.** The following obligations could not be discharged from the supplied inputs:

| Unverified obligation | Discharged by |
|---|---|
| Read current `config/test-commands.v2.toml` and confirm registry format | F0 commits `docs/reports/foundation-verified-facts.md` with citations, then registers commands and install script against verified format |
| Read workspace/package/build conventions and confirm deterministic dependency install pattern | F0 committed findings and scaffold implementation |
| Confirm repository root product path is greenfield and no existing product directory must be inspected | F0 committed findings; implementation uses only epic/ticket and integration tooling |
| Check `.lockedfiles` and record protection/approval status for the registry and product root | F0 committed findings; if locked, park/escalate rather than bypass |
| Confirm primary-source provider facts, transport, usage, tariffs, privacy, revocation, interviewer conversation transport, and evaluation model invocation/usage | F2 commits provider fact record under `products/video-call-evaluation-v4/docs/` before enabling supported behavior; unverifiable capabilities stay disabled and the affected feature parks/escalates |

No product-level under-specification is asserted at this stage; the epic is detailed. The interviewer conversation and the evaluation model invocation are assigned to the server-owned provider transport (C4, invoked by C7) because the dependency policy permits no separate AI SDK; their supporting facts are folded into F2's committed provider fact record with fail-closed disablement.

---

## Build Order Rationale

The build order is a strict total order. Each feature depends on all preceding features; the decomposition stage derives dependency edges from this order. Every member is completable solely by committing files to the workspace repository. No read-only discovery members are emitted. Required verification facts are folded into the first member touching the affected area and committed as reports.

1. **F0 — Foundation and Command Registry (C0).**  
   Depends on: none.  
   Delivers product scaffold, passing `build`, `test`, and `lint`, deterministic dependency-install script, command registration at `config/test-commands.v2.toml`, and committed foundation verified-facts report. Rationale: the epic requires the first runnable feature to supply and register these commands; every later runnable feature is gated by them. It also discharges unverifiable integration facts before any product behavior is written. If the registry or required path is locked/conflicting, the member parks/escalates.

2. **F1 — Observability and Redaction Primitives (C1).**  
   Depends on: F0.  
   Delivers allowlist logger, prohibited-field guard, metric registry, deterministic clock abstraction, failure-class enum, and shared enum/type primitives. Rationale: every subsequent component must emit allowlist-only logs and metrics; retrofitting observability after lifecycle/relay/evaluation risks prohibited-field leakage and weakens evidence tests.

3. **F2 — Provider Facts and Readiness Verification (C2).**  
   Depends on: F1.  
   Delivers dated primary-source provider fact record (including supported model and transport for the interviewer conversation and server-side evaluation invocation, server-observed usage semantics, and tariff-dated modalities), revocation registry, signature/binding/privacy/issue-time/age/expiry/remaining-freshness verifier, canonical `capturePermitted` decision, readiness route, and recheck/invalidation behavior. Rationale: INV-01 and P0-01 make readiness the first product authority gate. No media, session, relay, or spend behavior may precede it. Provider facts are committed before any supported behavior is enabled; capabilities the fact record cannot verify (conversation transport, evaluation usage) stay disabled and park/escalate.

4. **F3 — Session Authority and Lifecycle (C3).**  
   Depends on: F2.  
   Delivers in-memory session repository, admission with exact integer-cent reservation, bounds and defaults, setup→active→ending→settling→settled/released/blocked/expired phases, atomic single-use hash-backed capability chain with successors, session-event records, statement-summary approval mutation, evaluation attempt state, recovery cookie endpoint, read-only snapshot credential and authenticated snapshots, reconciliation support, process-loss handling, and evaluation prerequisite gate. Rationale: relay, usage, settlement, evidence, media, and evaluation all depend on server-owned session identity, phase, capability chain, generation, and reservation authority. Session creation consumes a fresh readiness decision, so it must follow F2.

5. **F4 — Provider Transport, Relay, Usage, and Settlement (C4).**  
   Depends on: F3.  
   Delivers production adapter construction with mocked-transport tests, explicit non-production adapter, server-owned transport selection, server-owned interviewer conversation driver and server-mediated interviewer-audio delivery, evaluation invocation surface on the transport adapter, relay envelope guard, source-generation admission, bounded visual-sampling guard, buffer clear, tariff-dated integer-cent ledger, independent upward rounding per charge, attributable in-flight spend definition and implementation, warning/cutoff predicates, ending/settling/settlement/release transitions, and evaluation settlement gate. Registers the mocked provider-transport test command in `config/test-commands.v2.toml` when its entrypoint first exists, as required. Rationale: transport/relay/usage/settlement consume session authority and readiness; media UI, interviewer audio, and evidence handoff require these server contracts. Warning/cutoff and settlement must exist before participant active views can render truthful state.

6. **F5 — Evidence Validity (C5).**  
   Depends on: F4.  
   Delivers evidence record schemas, ingestion from session/relay handoff metadata, statement-summary evidence accepted only from candidates approved via the C3 mutation and bound to session events, source-specific validators for statement summary, event, and transmitted-visual observation, same-session/expiry/ownership rejection, and invalid-evidence tests. Rationale: visual evidence requires transmission proof produced by relay; statement/event evidence requires session server time, source state, and session-event records. Evidence validity must exist before evaluation and report construction.

7. **F6 — Media Capture and Participant Session UI (C6).**  
   Depends on: F5.  
   Delivers disclosure-before-capture setup, independent source consent and states, genuine enabled activation path through production capture adapter, synthetic-activation rejection, generation capture and atomic post-resolution revalidation, stale-track disposal, sampling eligibility, stop/cleanup triggers, interviewer audio playback via the server-mediated session channel, 15-second authenticated snapshot reconciliation, and setup/active/warning/cutoff/safe-end/recovery/source-failure views. Registers the real-browser genuine-versus-synthetic activation test command when its entrypoint first exists. Rationale: the browser path consumes readiness, session authority, relay admission, and settlement/warning state, so it follows those contracts; it also needs source/transmission metadata contracts available for evidence handoff. Real-browser activation coverage is an epic requirement and must be registered at the first member where its entrypoint exists.

8. **F7 — Evaluation, Report Builder, and Report UI (C7).**  
   Depends on: F6.  
   Delivers evaluation prerequisite enforcement, evaluation model invocation through the F4 server-owned transport adapter with server-observed evaluation usage recorded post-settlement and truthful failure on missing usage, two-retry maximum driven by session-authority attempt state without expiry extension, protected-dimension/identity-proxy rejection, report item grounding and kind classification, report validation, navigable evidence links, fairness boundary and rehearsal-only disclaimer, evaluation failure/retry views, and report/expired-report views. Rationale: evaluation consumes settled/released authority from F4, current successor and attempt state from F3, the transport invocation surface from F4, and valid evidence from F5; the report UI completes the nominal accepted-end route from the participant views delivered in F6.

9. **F8 — Retention, Expiry, and Cross-Cutting Hardening (C8).**  
   Depends on: F7.  
   Delivers deterministic retry-safe expiry jobs for 24-hour report/evidence records and 90-day redacted operational/usage/reservation/settlement/audit records; no-raw-media persistence checks; allowlist logging and prohibited-field rejection across lifecycle, relay, and evaluation; required metrics coverage; retrieval/retry non-extension tests; and expiry view integration. Rationale: expiry jobs require the final report/evidence and operational record schemas. Cross-cutting redaction/observability hardening is verified once all producers and consumers exist, while primitives were available from F1.

10. **F9 — Validation Tooling and Pending Live Artifacts (C9).**  
    Depends on: F8.  
    Delivers credential-free dry-run probes with mocked provider/browser boundaries, non-dry-run probes that reject incomplete configuration before network/capture, operator runbook and checklist, strict JSON Schema for live outcomes, pending template and conforming pending example, positive/negative schema validation commands, and documentation distinguishing merge evidence, pending live work, and later committed live outcomes. Rationale: probes, runbook, checklist, and schema describe the completed product surface and must not be authored against incomplete contracts. This feature preserves the truthful live-validation boundary: merge artifacts are pending and credential-free, and live success exists only in a later committed outcome record.

**Command-registration milestones.** F0 registers deterministic dependency installation plus passing `build`, `test`, and `lint` without exception. F4 adds the mocked provider-transport test command when that entrypoint first exists. F6 adds the real-browser genuine-versus-synthetic activation test command when that entrypoint first exists. Every later runnable feature is gated by the registered commands.

---

## Requirement-to-Ticket Traceability Matrix

Every acceptance criterion (AC), invariant (INV), critical product statement (P0), and evidence-bar intent (EB) in the pinned epic maps to the features that own its implementation and tests. Feature IDs are the build-order members above; generated feature tickets cite these IDs and own concrete tests for them.

### Critical Product Statements

| ID | Feature(s) |
|---|---|
| P0-01 | F2, F6 |
| P0-02 | F6 |
| P0-03 | F4, F6 |
| P0-04 | F3, F4 |
| P0-05 | F3 |
| P0-06 | F4, F6 |
| P0-07 | F4 |
| P0-08 | F3, F4, F6 |
| P0-09 | F5, F7 |
| P0-10 | F1, F8 |
| P0-11 | F0, F4, F6 |
| P0-12 | F9 |

### Invariants

| ID | Feature(s) |
|---|---|
| INV-01 | F2 |
| INV-02 | F6 |
| INV-03 | F4, F6 |
| INV-04 | F3, F4, F6 |
| INV-05 | F3 |
| INV-06 | F3 |
| INV-07 | F4, F7 |
| INV-08 | F4, F7 |
| INV-09 | F5, F7, F8 |
| INV-10 | F7 |
| INV-11 | F4, F7 |
| INV-12 | F9 |

### Evidence-Bar Intents

| ID | Feature(s) |
|---|---|
| EB-01 | F2, F6 |
| EB-02 | F6 |
| EB-03 | F6 |
| EB-04 | F3 |
| EB-05 | F4 |
| EB-06 | F4, F6 |
| EB-07 | F4, F7 |
| EB-08 | F5, F7 |
| EB-09 | F8 |
| EB-10 | F9 |
| EB-11 | F2, F3, F4, F5, F6, F7 |
| EB-12 | F6, F7 |

### Acceptance Criteria

| ID | Feature(s) |
|---|---|
| AC-01 | F2, F6 |
| AC-02 | F6 |
| AC-03 | F6 |
| AC-04 | F3, F4 |
| AC-05 | F3 |
| AC-06 | F3 |
| AC-07 | F4, F6 |
| AC-08 | F4, F7 |
| AC-09 | F4, F7 |
| AC-10 | F5, F7 |
| AC-11 | F7 |
| AC-12 | F1, F8 |
| AC-13 | F5, F7, F8 |
| AC-14 | F4 |
| AC-15 | F0 |
| AC-16 | F6 |
| AC-17 | F3 |
| AC-18 | F3, F4, F7 |
| AC-19 | F2, F3, F4, F5, F6, F7 |
| AC-20 | F9 |
| AC-21 | F6, F7 |
| AC-22 | F1, F4, F8 |
| AC-23 | F4 |
| AC-24 | F7 |
| AC-25 | F8 |
| AC-26 | F6 |
| AC-27 | F2 |
| AC-28 | F9 |
| AC-29 | F3, F6 |
| AC-30 | F3, F6 |
| AC-31 | F5 |
| AC-32 | F9 |
| AC-33 | F0, F4, F6 |
| AC-34 | F3, F4, F7 |

```verdict
REPORT
```