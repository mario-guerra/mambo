# MAMBO-E-03 — Rehearsal v4 Architecture Specification (Decomposition Run)

**Status:** Plan-only; not authorized for dispatch. This specification does not grant run or ticket-dispatch authority.

**Scope authority:** `docs/epics/MAMBO-E-03-rehearsal-v4.md` (pinned ref `49eae38df9005bffd924ca21f91f87b021380793`). The epic brief is binding. The ratified PRD narrative explains intent; its machine-generated authority sections mirror the epic and cannot override it. No scope is widened beyond the epic.

**Clean-room:** This epic is the sole product authority. Implementation, review, and validation may receive only the assigned generated feature ticket and this epic as product-information inputs. They MUST NOT inspect any other product implementation, product ticket, product report, product branch, or product evidence. Shared repository tooling and configuration contracts may be inspected only for integration, and cannot add, remove, reinterpret, or change product behavior.

**Planning-run budget:** `Budget envelope: $15.00 USD` — records only this planning run's model-spend ceiling and does not replace any product, feature, session, or delivery budget.

**Product budgets (verbatim from epic):**
- The non-negotiable total Rehearsal v4 cost bound is **$140 USD overall**, covering attributable planning, retries, feature sessions, review, and verification.
- Each feature session starts with a sub-envelope of at most **$75 USD** and never more than the remaining overall balance. All sub-envelopes and concurrent reservations draw from that same balance.
- After planning, present the feature plan and remaining budget to the operator. Explicit operator ratification of both is required before feature dispatch; this epic does not authorize an automatic grant.
- This epic grants no ticket-dispatch authority and no permission to start a run.

**Phase-0 pre-flight status (unmet obligations and discharge owners):**
1. **No implementation source exists in the provided inputs.** This is greenfield. Existing product directories are read-only and were not inspected. There are no implementation files to read yet.
2. **`config/test-commands.v2.toml` format/contents were not provided.** C1 must inspect it, commit `products/video-call-evaluation-v4/docs/reports/command-registry-verified-facts.md` with `file:line` citations, and then implement registration in the same commit-deliverable member.
3. **`.lockedfiles` was not provided.** C1 must inspect it and record findings in the same committed report. If any required path is locked, park/escalate per epic rather than planning around it.
4. **Provider primary-source facts were not provided.** C3 must record dated facts, source links, and access dates under `products/video-call-evaluation-v4/docs/provider-facts/`. Any capability that cannot be verified from primary sources remains disabled. No provider behavior is invented here.
5. **Prior v4 spend was not provided.** The operator must reconcile prior spend and establish the remaining balance before any dispatch. This architecture assumes no remaining balance.
6. **Frozen-contract conflicts:** none are identifiable from the provided inputs because only the epic is present. C1/C3 must escalate any discovered conflict rather than planning around it.

**Execution-plane note:** Every sub-ticket derived from this specification must be completable solely by committing files to the workspace repository. No read-only discovery members and no acceptance criteria requiring operator-held artifacts, out-of-band approvals, or reporting back to the operator. Operator ratification and budget reconciliation are dispatch-stage governance gates, not ticket acceptance criteria.

---

## Component Boundaries

The three capability boundaries from the epic are preserved as one-way authority seams:

1. **Provider verification capability** owns fact records, attestation/deployed-configuration verification, server-time freshness, revocation, support decisions, and canonical capture-permission polarity. It owns no browser media or session lifecycle authority.
2. **Media, session, and relay capability** consumes readiness without reinterpretation and owns disclosure, browser-source generations, authenticated in-memory session state, bounded lifecycle, atomic capabilities, recovery, server provider transport, trusted usage, settlement, participant interview state, and evidence handoff metadata. It does not validate report meaning.
3. **Evaluation, retention, observability, and validation capability** consumes settled session evidence without inventing source or lifecycle state and owns evidence validity, evaluation, report presentation, expiry, redaction, metrics, probes, runbook, checklist, and pending live-evidence artifacts.

**Seam rule:** any change that gives a consumer authority to reinterpret producer state requires escalation. For example, C6 may not reinterpret `capturePermitted`; C7 may not invent session phase; C9 may not invent source state or transmission proof.

### Component inventory

| ID | Component | Capability owner | Responsibility | Explicit non-responsibility |
|---|---|---|---|---|
| C1 | Platform Skeleton, Command Registry & Verification Harness | Integration only | Next.js/React/TS/Tailwind/Vitest/Playwright/JSON-Schema project under `products/video-call-evaluation-v4/`; deterministic install; `build`/`test`/`lint` scripts; registry entries at `config/test-commands.v2.toml`; injected clock/ID/test harness; committed registry/locked-files verification report | Must not add product behavior; must not inspect or edit other product directories |
| C2 | Observability, Redaction & Retention Kernel | Capability 3 | Allowlist-only structured logger; prohibited-field rejection guard; metric registry with required metric names; retention classes and deterministic, retry-safe expiry sweeper; no external telemetry vendor | Does not own session/evidence/report semantics; does not invent state |
| C3 | Provider Verification | Capability 1 | Provider fact record schema and dated primary-source record; attestation/deployed-config verification; signature/org/project/model/transport/privacy/issue-time/age/expiry/revocation/binding/support predicates; server-time freshness; canonical `capturePermitted`; readiness recheck/revocation signal | Owns no browser media, session lifecycle, relay, or accounting |
| C4 | Session Authority, Capability Chain & Recovery | Capability 2 | Server-owned in-memory session repository; phase state machine; AC-29 bounds/defaults policy (supported durations, spend caps, defaults) in the shared policy module; session-creation validation and binding of topic and optional preset; exact reservation on creation; single-use hashed capability consume/issue atomically; separate recovery cookie; read-only rate-limited recovery; snapshot authority; process-loss non-recoverability | Does not validate report meaning; does not own provider transport |
| C5 | Accounting, Warning, Cutoff & Settlement | Capability 2 | Integer-cent ledger; tariff-dated modality entries; ceiling rounding per charge; trusted accrued + attributable in-flight spend; 80% time/spend warning (never reservation-only); cutoff; settlement/release; stuck-reservation detection; malformed/missing usage blocks evaluation | Does not own provider transport; does not estimate unsupported usage |
| C6 | Media Capture, Source Generation & Setup/Active UI | Capability 2 | Pre-capture disclosure; topic and optional-preset selection in setup (defaults initialized from the shared bounds policy; options validated against the frozen preset catalog); independent source selection/state; genuine activation only; composite authorization generations; atomic post-resolution revalidation; immediate stale-track stop; track-stop triggers; bounded visual sampling; snapshot reconciliation ≤15s; accessible setup/active UI | Does not own session authority, provider credentials, or report meaning; raw media never persists |
| C7 | Relay & Server Provider Transport | Capability 2 | Relay ingress validation for active session + current generation; transient buffer clearing; server-only provider transport adapters; explicit production vs non-production selection; production adapter construction exercised against mocked transport; server-observed usage event ingestion; termination on authority loss | Does not mutate session phase directly; requests safe end through C4; never exposes reusable provider authority to browser |
| C8 | Evidence Store & Validity | Capability 3 | Session-scoped evidence records: redacted statement summary, lifecycle/interview event, transmitted-visual observation with proof; payload discriminated union keyed on `kind`; source-specific validity; same-session linkage; rejection classes; 24h expiry registration; no raw-media schema | Does not invent source/lifecycle state; does not validate report meaning beyond evidence validity |
| C9 | Evaluation, Report, Fairness & Retry | Capability 3 | Evaluation authorization gate (settled/released + current successor); evaluation failure truth; max two participant-requested retries without expiry extension; report validation; prohibited-dimension guard; report sections and evidence links; session-bound retrieval; expiry presentation; accessibility | Does not invent evidence, source state, or settlement state |
| C10 | Validation Tooling & Pending Live Artifacts | Capability 3 | Credential-free dry-run probes with mocked provider/browser boundaries; non-dry-run probes that fail before network/capture on missing config; operator runbook; checklist; strict live-outcome JSON Schema; pending template and conforming pending example; positive/negative schema validation commands; pending-status enforcement | Must not claim live execution; must not require credentials or hardware at merge |

### Proposed module layout

All product files live under `products/video-call-evaluation-v4/`. The only file outside that root that may be changed is `config/test-commands.v2.toml` for command registration.

```text
products/video-call-evaluation-v4/
  app/                         # Next.js routes/pages
  src/
    provider/                  # C3: facts, predicates, readiness, revocation
    session/                   # C4: repository, state machine, capabilities, recovery
    accounting/                # C5: cents ledger, warning, cutoff, settlement
    media/                     # C6: browser capture adapter, generations, setup/active UI
    relay/                     # C7: relay ingress, provider transport adapters
    evidence/                  # C8: evidence store and validity rules
    evaluation/                # C9: evaluation, report, fairness guard
    observability/             # C2: logger, redaction guard, metrics, retention
    validation/                # C10: probes, schema validation helpers
    shared/                    # types, errors, clock, IDs, money display, AC-29 bounds/defaults policy, interview-preset catalog
  tests/
  docs/
    provider-facts/            # C3 primary-source facts with access dates
    reports/                   # C1 verified-facts reports
    runbooks/                  # C10
    schemas/                   # C10 live-outcome schema
    examples/                  # C10 pending template/example
  scripts/
```

### Requirement traceability

| Epic requirement | Primary components | Acceptance criteria |
|---|---|---|
| P0-01 Readiness first | C3, C4, C6 | AC-01, AC-27 |
| P0-02 Genuine activation | C6 | AC-02, AC-16 |
| P0-03 Generation safety | C6, C4, C7 | AC-03, AC-26 |
| P0-04 Bounded authority | C4, C5, C6 | AC-04, AC-14, AC-29 |
| P0-05 Atomic lifecycle | C4 | AC-05, AC-06, AC-17, AC-30 |
| P0-06 Server transport | C7, C6 | AC-07, AC-22 |
| P0-07 Trusted settlement | C5, C7, C9 | AC-08, AC-18, AC-23, AC-34 |
| P0-08 Safe completion | C4, C5, C6, C9 | AC-09, AC-21, AC-30 |
| P0-09 Grounded fairness | C8, C9 | AC-10, AC-11, AC-24, AC-31 |
| P0-10 Data minimization | C2, C8, C9 | AC-12, AC-13, AC-25, AC-32 |
| P0-11 Deterministic merge | C1, C6, C7, C10 | AC-15, AC-16, AC-17, AC-18, AC-19, AC-33 |
| P0-12 Truthful live status | C10 | AC-20, AC-28, AC-32 |

### State strategy and authority notes

- **Active session authority is in-memory only.** C4's repository is authoritative. Browser state, provider connection state, operational logs, and any process-local retention store cannot override it.
- **Process loss is truthful non-recoverability.** If C4 loses memory, affected sessions end safely and render a non-recoverable-session state. No continuity is fabricated.
- **Capability values are never exposed to browser JavaScript.** Capability values are carried only in `Secure; HttpOnly; SameSite=Strict` cookies, stored server-side only as hashes, and never appear in JSON response bodies, URLs, browser storage, logs, or persistence. Recovery returns a non-secret `chainHeadId` and may re-deliver the current capability cookie only if an unexpired unconsumed head exists.
- **Recovery is read-only and non-consuming.** It uses its own cookie and never accepts a capability cookie. It never repeats a mutation.
- **Topic and optional preset are session-scoped participant inputs.** Topic text (1–200 characters) and a catalog-validated `interviewPresetId` (or `null`) are bound at session creation, held only in process-local session state, and returned in participant snapshots so setup and active UI render the selected context. Topic text and preset input are prohibited in structured logs and rejected by the C2 guard; they appear in evidence only through approved redacted statement summaries.
- **Raw media is transient.** Audio, video, screen content, sampled frames, and relay buffers exist only in memory during transmission and are cleared after send or discard. No persistence schema or structured-log path exists for them.
- **Retention is process-local in this scope.** No external database is introduced. Reports/evidence expire within 24h; redacted operational/usage/reservation/settlement/audit records expire within 90d. Process loss may make records unavailable earlier; that is fail-closed and truthful, not fabricated continuity.
- **Command registry ownership:** C1 registers `build`, `test`, and `lint` from the first runnable feature. C6 adds the real-browser genuine-versus-synthetic activation test entry when its entrypoint exists. C7 adds mocked provider-transport test entries when their entrypoint exists. All registry edits are limited to command registration.

---

## Contracts

### Cross-boundary impact summary

This is a greenfield product. No existing product API, data model, or message-bus consumer is modified. The only shared repository contract touched is `config/test-commands.v2.toml` command registration. Internal downstream consumers of each contract are listed below; they must consume producer state without reinterpretation.

| Producer contract | Downstream consumers | Required consumption rule |
|---|---|---|
| `ReadinessDecision` (C3) | C4 session creation; C6 capture controls; C7 readiness recheck | `capturePermitted === true` is the only positive polarity. `false`, unknown, malformed, stale, or revoked means no capture. No consumer may reinterpret reason codes into permission. |
| `SessionSnapshot` (C4) | C6 UI/reconciliation; C7 relay validation; C9 evaluation gate | Phase, epochs, source states, warning/cutoff, settlement state are authoritative. Consumers may not infer a phase from transport or UI state. |
| `LedgerEntry` / settlement state (C5) | C4 cutoff; C7 termination; C9 evaluation authorization | Only server-observed supported usage creates ledger entries. Missing/malformed usage leaves unsettled and blocks evaluation. |
| `EvidenceRecord` / transmission proof (C8) | C9 evaluation/report | Evidence validity is source-specific and keyed on the payload's `kind` discriminant. Evaluation may not invent source authorization or transmission proof. |
| `AllowlistedLogEvent` / metrics (C2) | All components | Callers emit only allowlisted fields. Prohibited fields are rejected, not redacted silently. |
| `ProviderFactsRecord` (C3) | C3 readiness; C5 tariff lookup; C7 transport selection | Dated primary-source facts gate enabled capability. Unsupported/unverifiable capability is disabled. |

### Shared type contracts

```ts
// Internal accounting only. Never serialized to participant-facing APIs or views.
type Cents = number & { readonly __brand: "Cents" };
// Participant-facing money is rendered in dollars only.
type UsdDisplay = string; // e.g., "$3", "$0.42"

// AC-29 bounds and defaults. Single source of truth in the shared bounds policy
// module (owned by C4); C6 setup UI initializes controls from these constants.
// Participant-facing amounts are always rendered in dollars.
type DurationMinutes = 5 | 10 | 15;
type SpendCapDollars = 1 | 2 | 3 | 4 | 5;
const DEFAULT_DURATION_MINUTES: DurationMinutes = 10;
const DEFAULT_SPEND_CAP_DOLLARS: SpendCapDollars = 3;

type SourceKind = "microphone" | "camera" | "screen";
// Frozen product catalog of interview presets (C6-owned content module);
// session creation validates IDs against the catalog; null means no preset.
type InterviewPresetId = string & { readonly __brand: "InterviewPresetId" };
type SourceState =
  | "not_requested" | "requesting" | "active"
  | "denied" | "ended" | "unavailable" | "blocked";

type SessionPhase =
  | "created" | "active" | "ending" | "settling"
  | "settled" | "released" | "evaluation_authorized"
  | "evaluating" | "evaluation_failed" | "report_ready"
  | "expired" | "terminated" | "blocked";

type SettlementState = "not_started" | "settling" | "settled" | "released" | "blocked";
type ReservationState = "reserved" | "settled" | "released" | "unsettled_blocked";
type LimitState = "normal" | "warning" | "cutoff";

// Closed enum of participant-valid actions. Snapshots and errors carry only
// actions valid for the current authoritative state; "none" marks terminal,
// non-actionable states such as expired reports.
type NextAction =
  | "select_topic" | "review_disclosures" | "check_readiness"
  | "retry_readiness" | "grant_source" | "activate"
  | "wait_for_settlement" | "recover" | "evaluate"
  | "retry_evaluation" | "view_report" | "end" | "none";

interface AuthorizationGeneration {
  sessionEpoch: number; // readiness/session/relay/cutoff/end authority changes
  sourceEpoch: number;  // selection/end/block/denial changes for this source
}

type ReadinessReason =
  | "ok" | "malformed_input" | "unsupported_capability"
  | "unverifiable_configuration" | "invalid_signature"
  | "binding_mismatch" | "privacy_posture_rejected"
  | "future_issue_time" | "attestation_too_old"
  | "expired_or_insufficient_freshness" | "revoked";

// Topic and optional preset are session-scoped and validated at session
// creation; they are not part of readiness evaluation.
interface ReadinessRequest {
  schemaVersion: "v1";
  requestedDurationMinutes: DurationMinutes;
  requestedSources: SourceKind[];
}

interface ReadinessDecision {
  schemaVersion: "v1";
  decisionId: string;          // opaque, non-secret
  capturePermitted: boolean;   // true iff every predicate passes; default false
  reason: ReadinessReason;
  evaluatedAt: string;         // server ISO time
  expiresAt: string;           // covers duration + 5-minute settlement grace
  maxSupportedDurationMinutes: DurationMinutes;
  bindingId: string;           // opaque provider binding
  readinessVersion: number;
}

interface SessionCreateRequest {
  schemaVersion: "v1";
  decisionId: string;              // decisionId of a fresh capturePermitted === true decision
  topic: string;                   // 1–200 characters; participant-supplied; never logged
  interviewPresetId: InterviewPresetId | null; // null = no preset; must exist in preset catalog
  durationMinutes: DurationMinutes;
  spendCapDollars: SpendCapDollars;
  requestedSources: SourceKind[];  // must match the bound readiness decision; microphone required
}

interface ProviderFactsRecord {
  schemaVersion: "v1";
  provider: string;
  accessedAt: string;
  sources: Array<{ url: string; accessedAt: string; claim: string }>;
  supported: {
    models: string[];
    transports: string[];
    modalities: Array<"audio" | "visual">;
    usageEventSemantics: string;
    tariffs: Array<{
      tariffId: string;
      modality: "audio" | "visual";
      unit: "second" | "token" | "request";
      numerator: number;
      denominator: number;
      currency: "USD";
      tariffDate: string;
    }>;
    attestationOrDeployedConfigFacts: string;
    revocation: string;
    privacyPosture: string;
    retentionControls: string;
  };
  unsupported: string[];
}

interface ParticipantSnapshot {
  schemaVersion: "v1";
  sessionId: string;
  topic: string;                  // participant-selected; never logged
  interviewPresetId: InterviewPresetId | null;
  phase: SessionPhase;
  elapsedSeconds: number;          // server-computed
  durationMinutes: DurationMinutes;
  spendCapDisplay: UsdDisplay;
  trustedSpendDisplay: UsdDisplay;
  limitState: LimitState;
  warningState: "none" | "time_80" | "spend_80" | "both";
  sourceStates: Record<SourceKind, SourceState>;
  connectionState: "not_started" | "connected" | "degraded" | "lost";
  settlementState: SettlementState;
  reservationState: ReservationState;
  validNextActions: NextAction[];
  authorizationGeneration: AuthorizationGeneration;
}

type MutationRequest =
  | { schemaVersion: "v1"; type: "source_state"; source: SourceKind; state: SourceState; generation: AuthorizationGeneration }
  | { schemaVersion: "v1"; type: "activate"; generation: AuthorizationGeneration }
  | { schemaVersion: "v1"; type: "end"; generation: AuthorizationGeneration; reason: "participant_end" }
  | { schemaVersion: "v1"; type: "evaluate"; generation: AuthorizationGeneration }
  | { schemaVersion: "v1"; type: "retry_evaluation"; generation: AuthorizationGeneration };
// Server-originated endings (cutoff, authority_loss, connection_loss) are applied
// by C4/C5/C7 directly and are never accepted as client-asserted mutation reasons.

interface RecoveryResponse {
  schemaVersion: "v1";
  sessionId: string;
  phase: SessionPhase;
  chainHeadId: string;         // non-secret opaque identifier
  capabilityAvailable: boolean; // true only if unexpired unconsumed head exists
  snapshot: ParticipantSnapshot;
  recoveryExpiresAt: string;
}

interface SessionCreated {
  schemaVersion: "v1";
  snapshot: ParticipantSnapshot; // initial authoritative snapshot; includes sessionId
  recoveryExpiresAt: string;
  capabilityExpiresAt: string;   // capability value delivered only via Set-Cookie
}

interface RelayEnvelope {
  schemaVersion: "v1";
  sessionId: string;
  kind: "audio" | "visual";
  source: "microphone" | "camera" | "screen";
  generation: AuthorizationGeneration;
  sequence: number;
  payload: Uint8Array; // transient; never logged, persisted, or placed in storage
}

interface FrameTransmissionProof {
  proofId: string;
  sessionId: string;
  source: "camera" | "screen";
  generation: AuthorizationGeneration;
  transmittedAt: string; // server time
  frameSequence: number;
}

interface ProviderUsageEvent {
  schemaVersion: "v1";
  providerEventId: string;
  sessionId: string;
  modality: "audio" | "visual";
  quantity: string; // decimal string from server-observed provider event
  unit: "second" | "token" | "request";
  tariffDate: string;
  observedAt: string; // server time
}

interface LedgerEntry {
  ledgerEntryId: string;
  sessionId: string;
  modality: "audio" | "visual";
  tariffId: string;
  tariffDate: string;
  quantity: string;
  chargeCents: Cents; // ceil(quantity * tariff), independently per charge
  observedAt: string;
}

type EvidenceKind =
  | "statement_summary" | "lifecycle_event"
  | "interview_event" | "visual_observation";

// Tagged union: the `kind` discriminant selects the payload shape, and C8 keys
// source-specific validity rules on it. lifecycle_event and interview_event are
// distinct variants rather than an eventName convention.
type EvidencePayload =
  | { kind: "statement_summary"; summary: string; redacted: true; sessionEventId: string }
  | { kind: "lifecycle_event"; eventName: string; serverTime: string; sourceState: SourceState }
  | { kind: "interview_event"; eventName: string; serverTime: string; sourceState: SourceState }
  | { kind: "visual_observation"; observation: string; transmissionProofId: string; source: "camera" | "screen" };

interface EvidenceRecord {
  evidenceId: string;
  sessionId: string;
  createdAt: string;
  expiresAt: string; // no later than createdAt + 24h
  sourceStateAtCreation: SourceState;
  payload: EvidencePayload;
}

interface ReportItem {
  itemId: string;
  kind: "observation" | "coaching" | "next_action";
  text: string;
  evidenceIds: string[]; // at least one valid same-session evidence id
}

interface Report {
  reportId: string;
  sessionId: string;
  createdAt: string;
  expiresAt: string; // no later than createdAt + 24h
  strengths: ReportItem[];
  opportunities: ReportItem[];
  nextActions: ReportItem[];
  limitations: string[];
  fairnessBoundary: string;
  rehearsalOnlyDisclaimer: string;
  evidenceLinks: Array<{ evidenceId: string; label: string }>;
}

type ApiErrorCode =
  | "malformed_input" | "permission_denied" | "device_unavailable"
  | "provider_blocked" | "readiness_revoked" | "readiness_expired"
  | "connection_lost" | "cutoff" | "unsettled_usage"
  | "recovery_rejected" | "capability_consumed" | "capability_expired"
  | "evaluation_failed" | "retry_limit_reached" | "report_expired";

interface ApiError {
  schemaVersion: "v1";
  code: ApiErrorCode;
  phase: SessionPhase;
  message: string; // participant-safe; no sensitive data
  validNextActions: NextAction[];
}

type LogField =
  | "eventName" | "sessionCorrelationId" | "serverTimestamp" | "phase"
  | "readinessState" | "sourceState" | "limitState" | "reservationState"
  | "settlementState" | "outcome" | "tariffIdentifier" | "latencyBucket"
  | "retryCount" | "redactedFailureClass";

type AllowlistedLogEvent =
  Partial<Record<LogField, string | number | boolean | null>>
  & { eventName: string; serverTimestamp: string };

type MetricName =
  | "readiness_blocks" | "capture_before_readiness_rejections"
  | "active_sessions" | "cutoffs" | "stale_acquisition_disposals"
  | "stuck_reservations" | "settlement_latency_ms"
  | "recovery_outcomes" | "relay_terminations"
  | "evaluation_retries" | "invalid_evidence"
  | "redaction_rejections" | "retention_expiries";
```

### API surface

All session APIs return `Cache-Control: no-store`. JSON envelopes carry `schemaVersion: "v1"`. State-changing routes require same-origin `Origin` validation and `Content-Type: application/json` in addition to HttpOnly SameSite cookies.

| Route | Method | Auth | Purpose | Success | Truthful failure classes |
|---|---|---|---|---|---|
| `/api/readiness` | POST | None; rate-limited | Canonical readiness for selected duration/sources | `ReadinessDecision` | `malformed_input`, `unsupported_capability`, `unverifiable_configuration`, `readiness_revoked`, `readiness_expired`, 429 |
| `/api/sessions` | POST | Fresh readiness `decisionId` + `SessionCreateRequest` (topic, optional preset, bounds, sources consistent with the decision) | Create session, exact reservation, recovery and capability cookies | `SessionCreated` (no capability value in body) | readiness stale/revoked, `malformed_input` (topic, preset, bounds, source mismatch), 429 |
| `/api/sessions/{id}/mutations` | POST | Capability cookie only | `source_state`, `activate`, `end`, `evaluate`, `retry_evaluation` | `ParticipantSnapshot`; `Set-Cookie` successor capability | `capability_consumed`, `capability_expired`, `malformed_input`, phase conflict, retry limit, unsettled usage, 429 |
| `/api/sessions/{id}/recovery` | GET | Recovery cookie only | Read-only phase and chain head after ambiguous acknowledgement | `RecoveryResponse`; may `Set-Cookie` current capability if unexpired | `recovery_rejected`, expired/terminated state, 429 |
| `/api/sessions/{id}/snapshot` | GET | Recovery cookie | Authoritative snapshot for ≤15s reconciliation | `ParticipantSnapshot` | expired/terminated state, 429 |
| `/api/sessions/{id}/relay` | POST or WebSocket upgrade | Relay cookie only | Media envelope ingress | ack / close | inactive session, stale generation, unauthorized source, oversize/rate, 429 |
| `/api/sessions/{id}/report` | GET | Recovery cookie | Session-bound report retrieval | `Report` | `report_expired`, not ready, 429 |

**Cookie contract:**
- `mambo_cap`: capability value; `Secure; HttpOnly; SameSite=Strict; Path=/api/sessions/<id>/mutations`; single-use; hash-only server storage; fixed expiry at issue; never extended by recovery or retry.
- `mambo_recovery`: recovery authority; `Secure; HttpOnly; SameSite=Strict; Path=/api/sessions/<id>`; read-only; rate-limited; never accepted by mutation routes.
- `mambo_relay`: session- and generation-bound relay authority; `Secure; HttpOnly; SameSite=Strict; Path=/api/sessions/<id>/relay`; invalidated on any session/source epoch change, cutoff, end, or revocation.
- No cookie value, capability value, or recovery value appears in logs, URLs, JSON bodies, browser storage, or persistence.

**Rate limits (measurable defaults; constants in policy module and tested):**
- Readiness: 30 requests/min/IP.
- Session creation: 10 requests/min/IP.
- Recovery: 10 requests/min/session and 30 requests/min/IP; excess returns 429 with `Retry-After`; recovery remains non-consuming.
- Report retrieval: 30 requests/min/session.
- Relay: bounded per-session envelope rate with backpressure; excess envelopes are discarded/closed, never buffered unboundedly.

**Versioning:** envelope `schemaVersion: "v1"`. Additive fields only within `v1`. Breaking changes require a new route version and escalation. No external consumers exist at this greenfield stage.

### Data model

| Entity | Cardinality | Lifecycle |
|---|---|---|
| Session | 1 per rehearsal | Created from fresh readiness; binds topic and optional preset in process-local session state only; active; ending; settling; settled/released; evaluation; report; expired/terminated/blocked. Process loss makes it non-recoverable. |
| Reservation | 1—1 with Session | Created as exact selected dollar amount in integer cents; transitions reserved → settled/released or unsettled_blocked. |
| LedgerEntry | 1—N per Session | Append-only; created only from server-observed supported provider usage; tariff-dated; integer cents; ceiling-rounded per charge. |
| CapabilityRecord | 1—N per Session | Stores hash only; issued as successor; atomically consumed once; expires; never stores raw capability. |
| RecoveryAuthority | 1—1 per Session | Bound to recovery cookie hash; read-only; expires no later than session/report retention; never extends expiry. |
| SourceStateRecord | 1—N per Session | Per source and generation; requesting/active/denied/ended/unavailable/blocked; stale-generation reports rejected. |
| FrameTransmissionProof | 1—N per Session | Metadata only for authorized transmitted visual frames; no frame bytes; expires ≤24h after creation (aligned with the visual evidence it validates) and is swept with the 24h retention class; creation volume is bounded by the media sampling policy (at most one proof per active source per second, with a hard per-session ceiling constant in the policy module); used to validate visual evidence. |
| EvidenceRecord | 1—N per Session | Created from approved redacted summary, lifecycle/interview event, or transmitted visual observation; payload is a discriminated union keyed on `kind`; expires ≤24h; append-only until expiry. |
| Evaluation | 1—0..1 per Session | Requires settled/released + current successor; failure truthful; retry count max 2; retry does not extend expiry. |
| Report | 1—0..1 per Session | Created after successful evaluation; contains strengths, opportunities, next actions, limitations, fairness boundary, rehearsal-only disclaimer, evidence links; expires ≤24h. |
| AuditRecord | 1—N per Session | Redacted allowlisted operational record; expires ≤90d. |
| ExpiryJob | Scheduled per retention class | Deterministic, idempotent, retry-safe; no revival on retrieval or retry. |

### Security and authority

| Threat | Mitigation | Required test evidence |
|---|---|---|
| Capture before readiness | Server `capturePermitted === true` gate; controls disabled until disclosure + readiness; no media API call before positive decision | AC-01/EB-01: blocked, stale, revoked, future-issued, misbound, malformed, unsupported, insufficient freshness inputs cannot cause a permission prompt |
| Synthetic/programmatic activation | Only genuine enabled participant gesture invokes capture adapter; `isTrusted` and enabled-state checks; no exported programmatic activation path | AC-02/EB-03: real browser proves genuine activation reaches production capture adapter; synthetic activation rejected |
| Stale asynchronous acquisition | Capture composite `AuthorizationGeneration`; atomic post-resolution revalidation; stop every returned track on any failed check; stale tracks never active/rendered/sampled/relayed | AC-03/EB-02: delayed resolution after each invalidation class stops tracks before activation, rendering, sampling, or relay |
| Capability replay/cross-session use | 256-bit random capability; hash-only storage; atomic consume+apply+issue; session binding; fixed expiry; duplicate/expired/revoked/cross-session rejected | AC-05/AC-17: competing mutations, reuse, cross-session, expiry, concurrency |
| Recovery abuse or mutation replay | Separate HttpOnly recovery cookie; read-only endpoint; rate-limited; never accepts capability cookie; returns phase/head only | AC-06/AC-30: lost acknowledgement recovery never resubmits consumed capability and never invents client state |
| Secret/credential leakage | Provider API key/signing secret server-only; browser receives no reusable provider authority; bundle scan for forbidden secret values; HttpOnly cookies; allowlist logs | AC-07/AC-22: mocked production transport construction; browser bundle/API/persistence/log checks |
| Raw media persistence | Transient buffers only; no storage schema for raw media; buffers cleared after send/discard; prohibited-field logger guard | AC-12/AC-25: persistence and logging tests prove no raw-media path |
| CSRF on state-changing routes | `SameSite=Strict` cookies; `Origin` check; JSON content type; capability single-use | Route tests for cross-origin rejection |
| Unfair/protected-dimension evaluation | Prohibited-dimension guard rejects protected traits, identity proxies, appearance/accent judgments, socioeconomic signals, and optional visual-context absence; missing optional context is limitation only | AC-11: evaluation rejection tests |
| Unsettled usage bypass | Missing/malformed/unsupported/unattributable usage leaves reservation unsettled and blocks evaluation; release only when lifecycle proves no billable provider interaction could have occurred | AC-08/EB-07: missing/malformed usage cannot authorize evaluation |

**RBAC/ABAC:** Participant access is session-bound only. There is no runtime admin/operator role. Mutation authority is the capability cookie; read-only recovery/report/snapshot authority is the recovery cookie; relay authority is the relay cookie. No cookie grants a broader role than its purpose.

**Encryption:** TLS for transit. Cookies are `Secure`. No provider secret or raw media is persisted. This scope introduces no durable at-rest product store; process-local retention is used. Any future durable store is out of scope and requires escalation.

**Secret management:** Provider credentials/signing material exist only in server runtime configuration and are never sent to the browser, bundled, logged, or persisted. Deterministic merge uses explicit non-production adapters and fixtures.

### Resilience and timeout policy

- **Readiness freshness:** reject issue time more than 5 minutes in the future; reject attestation age greater than 24 hours; remaining freshness must cover selected duration + 5-minute settlement grace; recheck during session; invalidation revokes capture and relay before further input.
- **Readiness pre-verification short-circuit:** `/api/readiness` validates request shape and bounds first and rejects `malformed_input` before signature, attestation, or provider-fact work, bounding unauthenticated work; the rate limit remains enforced independently.
- **Bounds, defaults, and session input validation (AC-29):** Setup UI initializes controls from `DEFAULT_DURATION_MINUTES` (10) and `DEFAULT_SPEND_CAP_DOLLARS` ($3) exported by the shared bounds policy module. Session creation requires explicit valid values: missing or out-of-set `durationMinutes`/`spendCapDollars`, a topic outside 1–200 characters, an `interviewPresetId` not present in the frozen preset catalog, or `requestedSources` that do not match the bound readiness decision (or omit the required microphone) return `malformed_input` rather than silently defaulting. Admission reserves exactly the selected dollar amount.
- **Provider transport:** server-owned. Connect timeout 10s; relay send timeout 5s. Terminal transport failure requests safe end through C4. No automatic retry that could double-bill or produce unattributable usage. No permissive fallback.
- **Settlement:** after end/cutoff, session transitions through `ending` to `settling`. Trusted settlement or eligible release must complete before evaluation authorization. If provider activity occurred and trusted usage is missing/malformed/unsupported/unattributable, reservation remains `unsettled_blocked`, evaluation is blocked, and stuck-reservation metric fires after the 5-minute settlement grace.
- **Eligible release:** allowed only when server-observed lifecycle proves no billable provider interaction could have occurred (for example, no relay/provider session was ever established). It never substitutes for missing usage after provider activity.
- **Evaluation retry:** participant-requested only; maximum two retries; excess returns truthful `retry_limit_reached`; retry never extends session, evidence, capability, or report expiry.
- **Expiry jobs:** deterministic, idempotent, retry-safe. Retrieval or evaluation retry never extends expiry.
- **Snapshot reconciliation:** within 15 seconds; reconciliation stops invalid tracks before any further relay input.
- **Process loss:** affected sessions end safely; truthful non-recoverable-session message; no fabricated continuity.

### Observability

**Structured logs are allowlist-only.** Permitted fields are exactly: event name, opaque session correlation ID, server timestamp, phase, readiness state, source-state enum, limit state, reservation state, settlement state, outcome enum, tariff identifier, latency bucket, retry count, and redacted failure class.

**Prohibited fields (rejected, not silently redacted):** raw media, frame bytes, unredacted transcript text, participant topic text, report text, evidence summary text, provider credentials, signing material, session secrets, capability values or hashes, recovery values, cookies, attestation bodies or signatures, and direct participant identifiers. Topic text, preset input, and any field outside the allowlist (for example `topic`, `topicText`, `interviewPresetId`) are rejected; a guard test asserts topic and preset inputs cannot be logged. Rejection increments `redaction_rejections` and fails closed.

**Required metrics:** `readiness_blocks`, `capture_before_readiness_rejections`, `active_sessions`, `cutoffs`, `stale_acquisition_disposals`, `stuck_reservations`, `settlement_latency_ms`, `recovery_outcomes`, `relay_terminations`, `evaluation_retries`, `invalid_evidence`, `redaction_rejections`, `retention_expiries`.

**Alert thresholds (internal, measurable, tested):** any `stuck_reservations > 0`; `settlement_latency_ms` p95 greater than 5-minute settlement grace; any `redaction_rejections > 0`; any retention expiry failure; any `capture_before_readiness_rejections > 0`. No external telemetry vendor is used. Correlation uses the opaque session correlation ID; no direct participant identifiers.

### Non-functional requirements (measurable)

| NFR | Target | Verification |
|---|---|---|
| Server time authority | All duration, warning, cutoff, expiry, and freshness decisions use injected server clock; browser clocks and client usage never authoritative | Domain tests with skewed client clock; no authority path reads client time |
| Spend precision | Internal integer cents; every charge and modality ledger entry rounded upward independently; no float summation | Ledger tests with fractional tariffs; per-charge ceiling assertions |
| Bounds and defaults (AC-29) | Durations exactly 5/10/15 minutes with default 10; spend caps exactly $1–$5 whole dollars with default $3; admission reserves exactly the selected dollar amount; invalid or missing bounds rejected as `malformed_input` | Shared-policy unit tests; setup UI default render tests; C4 session-creation validation tests |
| Warning/cutoff | Warning at 80% elapsed duration or 80% of trusted accrued + attributable in-flight spend; never reservation-only; cutoff at 100% duration or trusted spend cap | AC-14/AC-23 tests |
| Participant money display | Every participant-facing amount rendered in dollars; cents never exposed | API/UI tests assert dollar strings only |
| Retention | Reports/evidence ≤24h; redacted operational/usage/reservation/settlement/audit records ≤90d; retrieval/retry never extend | Fake-clock expiry tests |
| Reconciliation | Authoritative snapshot reconciles within 15s and stops invalid tracks before further relay input | Fake-timer and delayed-resolution browser tests |
| Capability atomicity | Single-use, hash-only, successor-producing, atomic under concurrency | AC-17 concurrency tests |
| Recovery | Read-only, non-consuming, rate-limited, separate cookie, no mutation replay | AC-06/AC-30 tests |
| Accessibility | Warning/cutoff/end/settlement/recovery/evaluation failure/expiry are visible and accessibly announced; not color-only; valid next actions only | Component/browser accessibility assertions across states |
| Bundle secrecy | Browser bundles contain no provider secret, reusable provider authority, capability value, or recovery value | Build artifact scan test |
| Deterministic merge | No live credentials or participant hardware required; mocked provider/browser boundaries | Registered test commands pass in container |

---

## Data Flows

### Context diagram

```text
┌──────────────────┐        ┌─────────────────────────────────────────────┐        ┌──────────────────┐
│ Participant      │ HTTPS  │ Rehearsal v4 product boundary               │ server │ AI Provider      │
│ (browser)        │───────▶│ Next.js app + server-owned in-memory state  │───────▶│ (verified        │
│                  │◀───────│ products/video-call-evaluation-v4           │◀───────│  transport)      │
└────────┬─────────┘        └───────────────┬─────────────────────────────┘        └──────────────────┘
         │ genuine enabled gesture          │ allowlist logs / metrics
         ▼                                  ▼
┌──────────────────┐        ┌─────────────────────────────────────────────┐
│ Browser media    │        │ Process-local retention + deterministic     │
│ APIs (mic/camera/│        │ expiry sweeper: 24h reports/evidence;        │
│ screen)          │        │ 90d redacted operational records            │
└──────────────────┘        └─────────────────────────────────────────────┘
```

### Component/data-flow diagram

```text
                         ┌─────────────────────────────┐
                         │ C1 Platform Skeleton &      │
                         │ Command Registry            │
                         └──────────────┬──────────────┘
                                        │ build/test/lint + registry
                                        ▼
┌─────────────────────────────────────────────────────────────────────────────┐
│ C2 Observability, Redaction & Retention Kernel                              │
│ allowlist logger │ prohibited-field guard │ metrics │ retention sweeper      │
└─────────────────────────────────────────────────────────────────────────────┘
        ▲               ▲               ▲               ▲               ▲
        │               │               │               │               │
┌───────┴──────┐ ┌──────┴───────┐ ┌─────┴──────┐ ┌──────┴──────┐ ┌──────┴──────┐
│ C3 Provider  │ │ C4 Session   │ │ C5 Account │ │ C6 Media    │ │ C7 Relay &  │
│ Verification │─▶│ Authority &  │◀│ Warning/   │ │ Capture &   │ │ Provider    │
│ (readiness)  │ │ Capability   │ │ Cutoff/    │ │ Source Gen  │ │ Transport   │
└───────┬──────┘ │ Chain/Recov. │ │ Settlement │ └──────┬──────┘ └──────┬──────┘
        │        └──────┬───────┘ └─────┬──────┘        │               │
        │ readiness     │ session       │ ledger        │ envelopes     │ usage events
        ▼               ▼               ▼               ▼               ▼
┌─────────────────────────────────────────────────────────────────────────────┐
│ C8 Evidence & Validity ──▶ C9 Evaluation, Report, Fairness & Retry          │
│                              │                                               │
│                              ▼                                               │
│ C10 Validation Tooling & Pending Live Artifacts                             │
│ dry-run probes │ non-dry-run config gate │ schema │ runbook │ checklist       │
│ pending template/example │ no live-success claims                            │
└─────────────────────────────────────────────────────────────────────────────┘
```

**Arrow semantics:** C3 → C4/C6 is synchronous readiness consumption. C6 → C7 is synchronous relay ingress. C7 → C5 is server-observed usage ingestion. C4 → C8 is evidence handoff metadata. C8 → C9 is validated evidence consumption. C2 receives allowlisted events from all components; it never overrides state.

### Sequence 1 — Setup, readiness, activation, and stale-track failure

```text
Participant   Browser UI (C6)        Server C3/C4                 Browser Media API
    │              │                       │                            │
    │ select       │                       │                            │
    │ topic, preset, bounds                 │                            │
    │─────────────▶│ POST /readiness       │                            │
    │              │──────────────────────▶│ evaluate all predicates    │
    │              │◀──────────────────────│ {capturePermitted:false}   │
    │              │ [failure] render blocked state; controls stay disabled
    │              │                       │                            │
    │              │ POST /readiness (fresh)                            │
    │              │──────────────────────▶│ {capturePermitted:true}    │
    │              │ POST /sessions        │                            │
    │              │──────────────────────▶│ reserve exact $ cap; set   │
    │              │◀──────────────────────│ recovery + capability cookies
    │ genuine      │                       │                            │
    │ click mic    │ source_state(requesting)                           │
    │─────────────▶│──────────────────────▶│ record current epochs      │
    │              │ getUserMedia(gen)     │                            │
    │              │───────────────────────────────────────────────────▶│
    │              │◀───────────────────────────────────────────────────│ track resolved
    │              │ source_state(active, gen)                          │
    │              │──────────────────────▶│ atomic revalidate epochs,  │
    │              │                       │ readiness, session, phase  │
    │              │◀──────────────────────│ [if invalid] stopTracks=true
    │              │ stop all returned tracks immediately if invalid    │
    │              │ [if valid] activate mutation with capability cookie
    │              │──────────────────────▶│ consume cap; issue successor;
    │              │◀──────────────────────│ phase=active; Set-Cookie    │
    │              │                       │                            │
    │              │ [timeout/expiry during acquisition → revalidation false → stop tracks]
```

### Sequence 2 — Active interview, warning/cutoff, safe end, settlement

```text
Browser C6     Relay C7        Session C4       Accounting C5      Provider
   │              │                │                 │                │
   │ audio/visual │                │                 │                │
   │ envelope     │                │                 │                │
   │─────────────▶│ validate active phase, session epoch, source epoch, source active
   │              │───────────────▶│                │                │
   │              │ forward server-only transport     │                │
   │              │──────────────────────────────────────────────────▶│
   │              │                │                 │ usage event    │
   │              │                │                 │◀───────────────│
   │              │                │ ledger entry (ceil cents per charge)
   │              │                │◀────────────────│                │
   │              │                │ warning/cutoff evaluation          │
   │              │◀─ revoke relay │                 │                │
   │◀─ stop capture│               │ phase=ending    │                │
   │              │                │ settlement      │                │
   │              │                │────────────────▶│                │
   │              │                │ settled/released│                │
   │              │                │◀────────────────│                │
   │◀─ authoritative snapshot (≤15s reconciliation)  │                │
   │              │                │                 │                │
   │              │                │ [settlement grace timeout: no trusted usage → unsettled; evaluation blocked]
```

### Sequence 3 — Recovery, evaluation, retry, report, and expiry

```text
Client         Session C4         Evidence C8       Evaluation C9      Report Store
  │ POST mutation (cap cookie) ───▶ consume+apply+issue successor
  │ ◀── response lost ─────────────│
  │ GET /recovery (recovery cookie)│
  │───────────────────────────────▶│ read-only phase + chainHeadId
  │ ◀── 200 + Set-Cookie current capability (only if unexpired/unconsumed)
  │                                 │
  │ POST evaluate (cap cookie) ────▶ verify settled/released + successor
  │                                 │── validate evidence ──▶│
  │                                 │◀── validity ───────────│
  │                                 │── authorize ──────────▶│ run evaluation
  │                                 │                        │ validate items/fairness
  │                                 │                        │── save report (24h) ──▶│
  │ ◀── report / evaluation_failed (retryCount ≤2) ─────────│
  │ [retry >2 or expired] ◀── 409/410 blocked truthful state
  │ [report expired] GET /report ◀── 410 expired; no revival
```

### Data-flow invariants and no-silent-drop checks

1. **Readiness → capture:** C6 may invoke a browser media API only after a positive `ReadinessDecision` with `capturePermitted === true` and a fresh session authority. Any false/unknown/stale/revoked decision disables controls. C6 never reinterprets C3 reasons.
2. **Media → relay → provider → usage → accounting:** raw payloads are transient and cleared after send/discard. C7 validates active session and both epochs before forwarding. C7 ingests only server-observed provider usage events into C5. Missing/malformed/unsupported/unattributable usage is never estimated; it leaves the reservation unsettled and blocks evaluation.
3. **Session → evidence → evaluation → report:** C4/C7 hand off evidence metadata; C8 validates source-specific evidence and same-session linkage; C9 consumes only valid evidence and never invents source or transmission state. Every substantive report item has at least one valid same-session evidence ID.
4. **Recovery:** C4 recovery reads authoritative phase and chain head without consuming capability or repeating a mutation. It returns no capability value in the body; it may re-deliver an unexpired current capability cookie.
5. **Expiry:** C2's sweeper invokes registered store expirers deterministically. Retrieval and retry cannot extend expiry. Expired evidence/report is unavailable and cannot be revived.

---

## Risks

| ID | Risk | Impact | Mitigation | Owner |
|---|---|---|---|---|
| R1 | Provider primary-source facts cannot be verified from planning inputs | Enabled behavior could be unsupported or unsafe | C3 records dated primary-source facts with links/access dates; unverifiable capabilities remain disabled; conflicts escalate; no live claims at merge | C3 |
| R2 | `config/test-commands.v2.toml` format/registration semantics unknown | First runnable feature may register incorrectly or change shared behavior | C1 inspects registry and `.lockedfiles`, commits `command-registry-verified-facts.md` with `file:line` citations, then registers only command entries; escalate if shared contract demands product behavior | C1 |
| R3 | Capability delivery via HttpOnly cookie may interact awkwardly with framework routing/tests | Could tempt implementation to expose capability in JSON, violating AC-22 | Keep capability values out of JSON/URLs/logs; if cookie delivery is infeasible, escalate rather than weaken contract | C4 |
| R4 | Browser media races and delayed resolution | Stale tracks could activate, render, sample, or relay | Composite epochs, atomic post-resolution revalidation, immediate stop of all returned tracks, delayed-resolution tests for each invalidation class | C6 |
| R5 | Real-browser genuine-versus-synthetic activation test may be flaky or ambiguous | AC-02/EB-03 evidence weak | Use Playwright with managed browser and fake media devices; assert trusted event path reaches production capture adapter; synthetic `click()` path rejected; deterministic waits | C6 |
| R6 | Settlement ambiguity or missing provider usage | Evaluation could be authorized without trusted spend | Fail closed: unsettled blocks evaluation; eligible release only when lifecycle proves no billable interaction; stuck-reservation metric; no estimation | C5 |
| R7 | Process-local retention loses reports/evidence on process loss | Reports unavailable earlier than 24h | This is fail-closed and truthful; no fabricated continuity; if durable retention is required, it is out of scope and must escalate | C2/C4 |
| R8 | Accessibility announcements regress or are visual-only | Participants relying on assistive tech miss warning/cutoff/settlement states | ARIA live regions and explicit state labels across setup, active, warning, cutoff, safe end, recovery, evaluation failure, report, expiry; component tests | C6/C9 |
| R9 | WebSocket/provider-protocol dependency exceeds policy | Dependency-policy violation | Permit only if current verified provider transport requires it; record fact in provider facts; otherwise use permitted transport or escalate | C7 |
| R10 | Budget overrun or unreconciled prior spend | $140 overall / $75 sub-envelope breached | Operator reconciles prior spend before dispatch; sub-envelopes draw from remaining balance; no automatic grant; escalate if bound cannot be enforced | Governance |
| R11 | Clean-room leakage by downstream agents | Product behavior contaminated by forbidden context | Every generated ticket repeats clean-room rule; only assigned ticket + epic are product-information inputs; shared tooling inspection limited to integration | Decomposition |
| R12 | Locked file conflicts | Required path cannot be changed | C1 inspects `.lockedfiles` and records findings; if required path is locked, park/escalate per epic | C1 |
| R13 | Ambiguous acknowledgement handling tempts mutation replay | Duplicate lifecycle mutation or fabricated state | Recovery is read-only, separate cookie, non-consuming; consumed capability reuse fails closed; tests cover lost response and recovery expiry | C4 |
| R14 | Logging/metrics pressure leaks prohibited fields | Privacy breach | Allowlist-only logger; prohibited-field guard rejects rather than redacts, including participant topic text and preset input fields; redaction rejection metric; tests across lifecycle/relay/evaluation | C2 |

**Open questions / blockers to resolve during implementation (not deferred addenda):**
- Exact `config/test-commands.v2.toml` schema and existing command naming conventions — discharged by C1's committed verified-facts report.
- Exact `.lockedfiles` contents relevant to `products/video-call-evaluation-v4/` and `config/test-commands.v2.toml` — discharged by C1's committed report.
- Whether verified provider transport requires a WebSocket/provider-protocol package — discharged by C3's provider fact record; if yes, dependency must be within policy or escalated.
- Prior v4 spend reconciliation — operator dispatch-stage gate; not a ticket acceptance criterion.

No frozen-contract conflict is identifiable from the provided inputs. If C1 or C3 discovers one, escalation must state the exact conflict, affected IDs, evidence, safe parked state, and decision required; the plan must not work around it.

---

## Build Order Rationale

The build order is a **strict total order** over C1–C10. Decomposition should derive ticket dependency edges from this order. Adjacent components may be grouped into a coherent feature session only if the group preserves this order, preserves capability ownership, and includes each component's required tests and deliverables. No group may widen scope or weaken a seam.

| Order | Component | Depends on | Primary P0/AC | Why this position |
|---|---|---|---|---|
| 1 | **C1 Platform Skeleton, Command Registry & Verification Harness** | None | P0-11 / AC-15, AC-33 | First runnable feature must supply passing `build`, `test`, `lint` and register them at `config/test-commands.v2.toml`, plus deterministic install. Every later feature is gated by these commands. Also discharges the Phase-0 registry/locked-files verification gap by committing cited findings before/with registration. |
| 2 | **C2 Observability, Redaction & Retention Kernel** | C1 | P0-10 / AC-22, AC-25 | Every later component must log through the allowlist guard, emit required metrics, and register retention classes. Building this first prevents retrofitting redaction and retention across lifecycle, relay, and evaluation. |
| 3 | **C3 Provider Verification** | C1, C2 | P0-01 / AC-01, AC-27 | P0-01/INV-01 gates all media and session creation. Canonical `capturePermitted` and provider fact records must exist before any consumer can be built without reinterpreting readiness. Unsupported capability stays disabled. |
| 4 | **C4 Session Authority, Capability Chain & Recovery** | C3 | P0-04, P0-05 / AC-04, AC-05, AC-06, AC-17, AC-29, AC-30 | Server-owned in-memory authority, atomic capability chain, and read-only recovery are the spine for media authorization, accounting, relay, and evaluation. Session creation requires fresh readiness, so C3 must precede it. Also owns the AC-29 bounds/defaults policy and session-creation binding of topic and optional preset. |
| 5 | **C5 Accounting, Warning, Cutoff & Settlement** | C3, C4 | P0-04, P0-07 / AC-14, AC-23, AC-29 | Cutoff and settlement authority must exist before relay can carry provider usage. Integer-cent accounting, warning thresholds, and unsettled-usage blocking are prerequisites for safe relay integration and evaluation authorization. |
| 6 | **C6 Media Capture, Source Generation & Setup/Active UI** | C3, C4, C5 | P0-02, P0-03 / AC-02, AC-03, AC-16, AC-26, AC-29 | Genuine activation and generation safety consume readiness and session epochs; active UI must render authoritative warning/cutoff/spend states from C5. Setup UI initializes AC-29 defaults from the shared bounds policy and binds topic/preset selection into session creation. Must precede relay because relay validates source envelopes and epochs. |
| 7 | **C7 Relay & Server Provider Transport** | C4, C5, C6 | P0-06, P0-07 / AC-07, AC-08, AC-23 | Relay is the only path for browser media envelopes and server-observed usage. It needs session authority (C4), accounting ingestion (C5), and capture envelopes/epochs (C6). Production adapter construction is tested with mocked transport; browser never receives reusable authority. |
| 8 | **C8 Evidence Store & Validity** | C4, C5, C7 | P0-09 / AC-10, AC-31 | Evidence needs session lifecycle metadata, settlement state, and actual visual transmission proof from relay. Evaluation cannot be built truthfully before source-specific evidence validity exists. |
| 9 | **C9 Evaluation, Report, Fairness & Retry** | C4, C5, C8 | P0-07, P0-09 / AC-09, AC-11, AC-18, AC-24, AC-34 | Final participant value: requires settled/released session, valid current successor, and validated same-session evidence. Fairness guard, retry cap, report validation, retrieval, and expiry presentation belong here. |
| 10 | **C10 Validation Tooling & Pending Live Artifacts** | C1–C9 | P0-12 / AC-20, AC-28, AC-32 | Dry-run and non-dry-run probes must exercise the full stack: readiness, capture, relay, settlement, evaluation, retention. Merge artifacts remain pending and credential-free; no live-success claim. |

**Ordering justification:**
- **Authority flows one way:** provider verification (C3) → media/session/relay (C4–C7) → evaluation/evidence/validation (C8–C10). No later component is allowed to reinterpret an earlier producer's state.
- **Safety gates precede exposure:** readiness gates media; session/accounting gates relay; settlement and evidence gate evaluation; validation artifacts come after the behaviors they validate.
- **Commit-only feasibility:** each component can be completed by committing files under `products/video-call-evaluation-v4/` (plus registry entries where explicitly owned). C1's verification report is committed; C3's provider fact record is committed; C10's probes/schema/runbook/checklist/pending example are committed. No member requires operator-held artifacts or read-only discovery.
- **Budget control:** this order keeps the first feature small and runnable, then builds only the capabilities required for the next safety gate. Feature sessions remain at or under the $75 sub-envelope and draw from the reconciled $140 overall bound. Dispatch still requires explicit operator ratification of the feature plan and remaining budget.

**Decomposition constraints:**
- Every generated ticket MUST repeat the clean-room and forbidden-context rule and cite applicable P0/AC IDs from the epic.
- Every ticket MUST state exact deliverable paths under `products/video-call-evaluation-v4/` (and `config/test-commands.v2.toml` only for command registration).
- Every ticket MUST own concrete tests for its cited criteria; tests must exercise production routes, components, and domain behavior rather than file-presence assertions.
- No ticket may require live credentials, signing keys, configured provider project, operator hardware, or operator participation.
- No ticket may claim live-validation success; live outcomes are produced later and committed only as a later outcome record.
- If a ticket discovers a provider fact conflict, a locked path, a registry-format conflict, or an out-of-policy dependency, it must fail closed and escalate rather than weakening capture, privacy, lifecycle, settlement, fairness, or evidence behavior.

```verdict
REPORT
```