/**
 * Rehearsal v5 — shared contract kernel (MAMBO-E-04 Component F0).
 *
 * `lib/contracts/index.ts` is the single compiled source of truth for every
 * cross-lane type, closed enum, API request/response envelope, exported seam
 * interface, and canonical value named in the architecture specification
 * (MAMBO-E-04 — Rehearsal v5).
 *
 * Rules for this module:
 * - Pure TypeScript: types and constants only. No behavioral implementation,
 *   no runtime imports (no Next.js, React, Tailwind, or server-only libraries),
 *   no secrets, and no API routes.
 * - Every cross-lane consumer imports these symbols verbatim and does not
 *   redeclare seam types locally.
 * - Parallel lanes must not modify `lib/contracts/**`; a seam change that
 *   gives a consumer authority to reinterpret producer state requires
 *   escalation.
 */

/* -------------------------------------------------------------------------- */
/* Closed enums                                                               */
/* -------------------------------------------------------------------------- */

export const SOURCE_KINDS = ["microphone", "camera", "screen"] as const;
export type SourceKind = (typeof SOURCE_KINDS)[number];

export const SOURCE_STATES = [
  "not_requested",
  "requesting",
  "active",
  "denied",
  "ended",
  "unavailable",
  "blocked",
] as const;
export type SourceState = (typeof SOURCE_STATES)[number];

export const CONNECTION_STATES = [
  "connected",
  "reconnecting",
  "lost",
  "closed",
] as const;
export type ConnectionState = (typeof CONNECTION_STATES)[number];

export const PHASES = [
  "created",
  "active",
  "ending",
  "settling",
  "settled",
  "released",
  "evaluation_authorized",
  "evaluating",
  "evaluation_failed",
  "report_ready",
  "expired",
  "blocked",
] as const;
export type Phase = (typeof PHASES)[number];

export const SETTLEMENT_STATES = [
  "not_started",
  "settling",
  "settled",
  "released",
  "blocked_unsettled",
] as const;
export type SettlementState = (typeof SETTLEMENT_STATES)[number];

export const RESERVATION_STATES = [
  "none",
  "reserved",
  "partially_settled",
  "settled",
  "released",
] as const;
export type ReservationState = (typeof RESERVATION_STATES)[number];

export const LIMIT_STATES = ["none", "warning", "cutoff"] as const;
export type LimitState = (typeof LIMIT_STATES)[number];

export const WARNING_REASONS = [
  "none",
  "time_80",
  "spend_80",
  "both",
] as const;
export type WarningReason = (typeof WARNING_REASONS)[number];

export const READINESS_REASONS = [
  "supported",
  "missing_signature",
  "invalid_signature",
  "organization_mismatch",
  "project_mismatch",
  "model_unsupported",
  "transport_unsupported",
  "privacy_posture_unverified",
  "issue_time_in_future",
  "attestation_too_old",
  "expires_during_operating_window",
  "insufficient_remaining_freshness",
  "binding_mismatch",
  "revoked",
  "malformed_input",
  "unsupported_capability",
  "unverifiable_configuration",
] as const;
export type ReadinessReason = (typeof READINESS_REASONS)[number];

export const REPORT_ITEM_KINDS = [
  "observation",
  "coaching",
  "next_action",
] as const;
export type ReportItemKind = (typeof REPORT_ITEM_KINDS)[number];

export const EVIDENCE_KINDS = [
  "statement_summary",
  "lifecycle_event",
  "interview_event",
  "transmitted_visual_observation",
] as const;
export type EvidenceKind = (typeof EVIDENCE_KINDS)[number];

export const NEXT_ACTIONS = [
  "review_disclosure",
  "recheck_readiness",
  "recover_session",
  "enable_microphone",
  "select_optional_source",
  "end_session",
  "retry_evaluation",
  "view_report",
  "return_to_setup",
  "none",
] as const;
export type NextAction = (typeof NEXT_ACTIONS)[number];

export const RUNTIME_PROFILES = ["production", "deterministic_test"] as const;
export type RuntimeProfile = (typeof RUNTIME_PROFILES)[number];

export const ERROR_CODES = [
  "malformed_request",
  "readiness_blocked",
  "session_exists",
  "invalid_capability",
  "evaluation_not_authorized",
  "retry_limit_reached",
  "recovery_rate_limited",
  "snapshot_rate_limited",
  "session_not_found",
  "session_expired",
  "process_loss",
  "relay_rejected",
  "report_not_ready",
  "report_expired",
  "internal_error",
] as const;
export type ErrorCode = (typeof ERROR_CODES)[number];

/* -------------------------------------------------------------------------- */
/* Canonical values                                                           */
/* -------------------------------------------------------------------------- */

export const SUPPORTED_DURATION_MINUTES = [5, 10, 15] as const;
export type DurationMinutes = (typeof SUPPORTED_DURATION_MINUTES)[number];
export const DEFAULT_DURATION_MINUTES: DurationMinutes = 10;

export const SUPPORTED_SPEND_CAP_DOLLARS = [1, 2, 3, 4, 5] as const;
export type SpendCapDollars = (typeof SUPPORTED_SPEND_CAP_DOLLARS)[number];
export const DEFAULT_SPEND_CAP_DOLLARS: SpendCapDollars = 3;

/** Internal accounting is integer US cents; participant-facing views render dollars. */
export const CENTS_PER_DOLLAR = 100;

/** Warning begins at 80% elapsed duration or 80% of the selected spend cap. */
export const WARNING_BASIS_PERCENT = 80;

/** Remaining freshness must cover the selected duration plus this settlement grace. */
export const SETTLEMENT_GRACE_SECONDS = 300;

/** Provider issue times more than this many seconds in the future are rejected. */
export const READINESS_FUTURE_SKEW_LIMIT_SECONDS = 300;

/** Provider attestations older than this many hours are rejected. */
export const ATTESTATION_MAX_AGE_HOURS = 24;

/** Reports expire no later than this many hours after creation. */
export const REPORT_TTL_HOURS = 24;

/** Evidence expires no later than this many hours after creation. */
export const EVIDENCE_TTL_HOURS = 24;

/** Redacted operational records expire no later than this many days after creation. */
export const OPERATIONAL_RECORD_TTL_DAYS = 90;

/** Maximum participant-requested evaluation retries. */
export const EVALUATION_RETRY_MAXIMUM = 2;
export type EvaluationRetryCount = 0 | 1 | 2;

export interface RateLimitPolicy {
  readonly maxRequests: number;
  readonly windowSeconds: number;
}

/** Token bucket for `GET /api/sessions/{id}/recovery`. */
export const RECOVERY_RATE_LIMIT = {
  maxRequests: 10,
  windowSeconds: 60,
} as const satisfies RateLimitPolicy;

/** Token bucket for `GET /api/sessions/{id}/snapshot`. */
export const SNAPSHOT_RATE_LIMIT = {
  maxRequests: 12,
  windowSeconds: 60,
} as const satisfies RateLimitPolicy;

/** Client snapshot reconciliation interval; invalid tracks stop before further relay input. */
export const SNAPSHOT_RECONCILIATION_INTERVAL_SECONDS = 15;

/** Capabilities are 256-bit random opaque values, stored server-side only as hashes. */
export const CAPABILITY_ENTROPY_BITS = 256;

/** Cache-Control policy for session-scoped and readiness responses. */
export const NO_STORE_CACHE_CONTROL = "no-store";

/* -------------------------------------------------------------------------- */
/* API contracts                                                              */
/* -------------------------------------------------------------------------- */

export type ApiSuccess<T> = { ok: true; data: T };

export type ApiFailure = {
  ok: false;
  error: {
    code: ErrorCode;
    retryable: boolean;
    nextActions: NextAction[];
    /**
     * Safe, non-sensitive message. Never contains raw media, transcript,
     * topic, report text, secrets, capabilities, or cookies.
     */
    message: string;
  };
};

export type ApiResponse<T> = ApiSuccess<T> | ApiFailure;

/** `POST /api/readiness` request body. */
export interface ReadinessRequest {
  durationMinutes: DurationMinutes;
}

/** Canonical `capturePermitted === true` iff every readiness predicate passes. */
export interface ReadinessDecision {
  capturePermitted: boolean;
  reason: ReadinessReason;
  checkedAtServer: IsoTimestamp;
  validUntilServer: IsoTimestamp;
  operatingWindowSeconds: number;
}

/** `POST /api/sessions` request body. Topic and preset are transient session context. */
export interface SessionCreationRequest {
  topic: string;
  preset?: string;
  durationMinutes: DurationMinutes;
  spendCapDollars: SpendCapDollars;
  cameraSelected: boolean;
  screenSelected: boolean;
}

/** `POST /api/sessions` success payload. */
export interface SessionCreationResponse {
  sessionId: SessionId;
  bounds: SessionBounds;
  phase: Extract<Phase, "created" | "active">;
  spendCapDollars: SpendCapDollars;
  sourceSelections: SourceSelections;
  capability: CapabilityValue;
  authorizationGeneration: AuthorizationGeneration;
}

export const SESSION_COMMAND_ACTIONS = [
  "end_session",
  "select_sources",
  "request_evaluation",
  "retry_evaluation",
] as const;
export type SessionCommandAction = (typeof SESSION_COMMAND_ACTIONS)[number];

/** Payload for commands that carry no client-supplied data. */
export type NoCommandPayload = Record<string, never>;

export interface SelectSourcesPayload {
  sourceSelections: SourceSelections;
}

export interface EndSessionCommand {
  capability: CapabilityValue;
  action: "end_session";
  payload?: NoCommandPayload;
}

export interface SelectSourcesCommand {
  capability: CapabilityValue;
  action: "select_sources";
  payload: SelectSourcesPayload;
}

export interface RequestEvaluationCommand {
  capability: CapabilityValue;
  action: "request_evaluation";
  payload?: NoCommandPayload;
}

export interface RetryEvaluationCommand {
  capability: CapabilityValue;
  action: "retry_evaluation";
  payload?: NoCommandPayload;
}

/** `POST /api/sessions/{id}/commands` request body. */
export type SessionCommandRequest =
  | EndSessionCommand
  | SelectSourcesCommand
  | RequestEvaluationCommand
  | RetryEvaluationCommand;

/** `POST /api/sessions/{id}/commands` success payload. */
export interface SessionCommandResponse {
  successorCapability: CapabilityValue;
  phase: Phase;
  state: SessionState;
  /**
   * Post-mutation authoritative value: `select_sources` returns the incremented
   * generation; every other accepted command returns the unchanged value.
   */
  authorizationGeneration: AuthorizationGeneration;
}

/** `GET /api/sessions/{id}/recovery` success payload (read-only, non-consuming). */
export interface RecoveryResponse {
  phase: Phase;
  capabilityChainHead: CapabilityHash;
}

/** `GET /api/sessions/{id}/snapshot` success payload (authoritative reconciliation). */
export interface SnapshotResponse {
  phase: Phase;
  connectionStateHint: ConnectionState;
  bounds: SessionBounds;
  elapsedSecondsServer: number;
  trustedAccruedCents: IntegerCents;
  attributableInFlightCents: IntegerCents;
  spendCapCents: IntegerCents;
  warningReason: WarningReason;
  limitState: LimitState;
  sourceSelections: SourceSelections;
  authorizationGeneration: AuthorizationGeneration;
  capabilityChainHead: CapabilityHash;
  settlementState: SettlementState;
}

/** Modality of relayed media and provider usage; never persisted. */
export const MODALITIES = ["audio", "visual"] as const;
export type Modality = (typeof MODALITIES)[number];

/** Transient relay payload; buffers clear after send or discard. */
export interface RelayPayload {
  mimeType: string;
  /** Base64-encoded transient media bytes; never persisted or logged. */
  data: string;
}

/** `POST /api/sessions/{id}/relay` request body. */
export interface RelayEnvelope {
  kind: Modality;
  sourceKind: SourceKind;
  authorizationGeneration: AuthorizationGeneration;
  sequence: number;
  payload: RelayPayload;
}

/** Accepted relay diagnostic response; `connectionState` never overrides a newer snapshot. */
export interface RelayAcceptedResponse {
  accepted: true;
  connectionState?: ConnectionState;
}

/** `GET /api/sessions/{id}/report` success payload. */
export type ReportResponse = ReportRecord;

/* -------------------------------------------------------------------------- */
/* Data model types                                                           */
/* -------------------------------------------------------------------------- */

/** Opaque server-issued session identifier. */
export type SessionId = string;
/** Opaque 256-bit single-use capability value; browser memory only. */
export type CapabilityValue = string;
/** Hash of a capability value; the only capability form stored server-side. */
export type CapabilityHash = string;
/** Hash of a recovery cookie value; the only recovery form stored server-side. */
export type RecoveryCookieHash = string;
export type EvidenceId = string;
export type ReportId = string;
export type LedgerEntryId = string;
export type IsoTimestamp = string;
export type IntegerCents = number;
export type AuthorizationGeneration = number;

/** Independent per-source selection; microphone is required, camera and screen are optional. */
export type SourceSelections = Record<SourceKind, boolean>;

/** Visible session bounds; reservation always equals the selected cap in cents. */
export interface SessionBounds {
  durationMinutes: DurationMinutes;
  spendCapCents: IntegerCents;
  reservationCents: IntegerCents;
}

/** Authoritative session state projection; never derived from browser clocks or usage. */
export interface SessionState {
  phase: Phase;
  bounds: SessionBounds;
  elapsedSecondsServer: number;
  trustedAccruedCents: IntegerCents;
  attributableInFlightCents: IntegerCents;
  spendCapCents: IntegerCents;
  warningReason: WarningReason;
  limitState: LimitState;
  sourceSelections: SourceSelections;
  authorizationGeneration: AuthorizationGeneration;
  reservationState: ReservationState;
  settlementState: SettlementState;
  retryCount: EvaluationRetryCount;
}

/** In-memory server-authoritative session record. */
export interface SessionRecord {
  sessionId: SessionId;
  recoveryCookieHash: RecoveryCookieHash;
  capabilityChainHeadHash: CapabilityHash;
  capabilityChainHeadIssuedAtServer: IsoTimestamp;
  phase: Phase;
  bounds: SessionBounds;
  sourceSelections: SourceSelections;
  authorizationGeneration: AuthorizationGeneration;
  warningReason: WarningReason;
  limitState: LimitState;
  reservationState: ReservationState;
  settlementState: SettlementState;
  ledgerEntryIds: LedgerEntryId[];
  retryCount: EvaluationRetryCount;
  reportId: ReportId | null;
  createdAtServer: IsoTimestamp;
  expiresAtServer: IsoTimestamp;
}

/** Server-side capability record; hash-only, single-use, session-bound. */
export interface CapabilityRecord {
  capabilityHash: CapabilityHash;
  sessionId: SessionId;
  issuedAtServer: IsoTimestamp;
  expiresAtServer: IsoTimestamp;
  consumed: boolean;
  revoked: boolean;
}

export const LEDGER_ENTRY_STATES = [
  "in_flight",
  "accrued",
  "settled",
  "rejected",
] as const;
export type LedgerEntryState = (typeof LEDGER_ENTRY_STATES)[number];

/** Tariff-dated, modality-specific ledger entry; amount is independent integer cents. */
export interface LedgerEntry {
  ledgerEntryId: LedgerEntryId;
  sessionId: SessionId;
  tariffId: string;
  tariffEffectiveDate: string;
  modality: Modality;
  providerEventId: string;
  amountCents: IntegerCents;
  state: LedgerEntryState;
  recordedAtServer: IsoTimestamp;
}

/** Server-observed, supported provider usage event feeding the internal `UsageSink`. */
export interface ProviderUsageEvent {
  providerEventId: string;
  sessionId: SessionId;
  modality: Modality;
  tariffId: string;
  tariffEffectiveDate: string;
  occurredAtServer: IsoTimestamp;
  /** Provider-reported charge in decimal USD; normalized to integer cents rounded upward. */
  chargeUsd: number;
}

export interface EvidenceRecordBase {
  evidenceId: EvidenceId;
  sessionId: SessionId;
  recordedAtServer: IsoTimestamp;
  /** No later than 24 hours after `recordedAtServer`. */
  expiresAtServer: IsoTimestamp;
  sourceKind?: SourceKind;
  sourceState?: SourceState;
}

/** Redacted, session-scoped evidence; never carries raw media or frames. */
export type EvidenceRecord =
  | (EvidenceRecordBase & {
      kind: "statement_summary";
      statementSummary: string;
    })
  | (EvidenceRecordBase & {
      kind: "lifecycle_event";
      event: string;
    })
  | (EvidenceRecordBase & {
      kind: "interview_event";
      event: string;
    })
  | (EvidenceRecordBase & {
      kind: "transmitted_visual_observation";
      observation: string;
      sourceKind: SourceKind;
      transmissionProofId: string;
    });

/** Source-specific evidence content submitted to `EvidenceStore.validateAndAppend`. */
export type EvidenceDraft =
  | { kind: "statement_summary"; statementSummary: string }
  | { kind: "lifecycle_event"; event: string; sourceKind?: SourceKind; sourceState?: SourceState }
  | { kind: "interview_event"; event: string; sourceKind?: SourceKind; sourceState?: SourceState }
  | {
      kind: "transmitted_visual_observation";
      observation: string;
      sourceKind: SourceKind;
      sourceState: SourceState;
      transmissionProofId: string;
    };

export interface EvidenceAppendRequest {
  sessionId: SessionId;
  draft: EvidenceDraft;
  serverNow: Date;
}

/** Each substantive report item links at least one valid same-session evidence ID. */
export interface ReportItem {
  itemId: string;
  kind: ReportItemKind;
  text: string;
  evidenceIds: EvidenceId[];
}

/** Report record; expires no later than 24 hours after creation. */
export interface ReportRecord {
  reportId: ReportId;
  sessionId: SessionId;
  createdAtServer: IsoTimestamp;
  expiresAtServer: IsoTimestamp;
  strengths: ReportItem[];
  opportunities: ReportItem[];
  nextActions: ReportItem[];
  limitations: string[];
  fairnessBoundary: string;
  rehearsalOnlyDisclaimer: string;
}

export const OPERATIONAL_RECORD_KINDS = [
  "operational",
  "usage",
  "reservation",
  "settlement",
  "audit",
] as const;
export type OperationalRecordKind = (typeof OPERATIONAL_RECORD_KINDS)[number];

/** Redacted operational record; expires no later than 90 days after creation. */
export interface OperationalRecord {
  recordId: string;
  kind: OperationalRecordKind;
  sessionId: SessionId | null;
  recordedAtServer: IsoTimestamp;
  expiresAtServer: IsoTimestamp;
  phase?: Phase;
  outcome?: LogOutcome;
  tariffId?: string;
  latencyBucket?: string;
  retryCount?: EvaluationRetryCount;
  failureClass?: string;
}

export const PROVIDER_FACT_STATUSES = [
  "supported",
  "unsupported",
  "unverifiable",
] as const;
export type ProviderFactStatus = (typeof PROVIDER_FACT_STATUSES)[number];

export const CAPABILITY_DECISIONS = ["enabled", "disabled"] as const;
export type CapabilityDecision = (typeof CAPABILITY_DECISIONS)[number];

/** Dated primary-source reference backing a provider fact claim. */
export interface ProviderSourceReference {
  title: string;
  url: string;
  /** ISO calendar date the source was accessed. */
  accessedOn: string;
}

/** Dated primary-source claim about a provider capability. */
export interface ProviderFactClaim {
  claim: string;
  status: ProviderFactStatus;
  sourceUrl: string;
  /** ISO calendar date the source was accessed. */
  accessedOn: string;
}

/**
 * Provider fact record published under `docs/provider-facts/**`. Unsupported or
 * unverifiable capability stays disabled; there is no permissive fallback.
 */
export interface ProviderFactRecord {
  factId: string;
  provider: string;
  capability: string;
  /** ISO calendar date the fact record was recorded. */
  recordedOn: string;
  sources: ProviderSourceReference[];
  claims: ProviderFactClaim[];
  capabilityDecision: CapabilityDecision;
}

export const LOG_OUTCOMES = [
  "success",
  "failure",
  "rejected",
  "blocked",
] as const;
export type LogOutcome = (typeof LOG_OUTCOMES)[number];

/** Allowlist-only structured log event; no prohibited field may be added. */
export interface AllowedLogEvent {
  event: string;
  sessionCorrelationId: string;
  serverTimestamp: IsoTimestamp;
  phase?: Phase;
  readinessReason?: ReadinessReason;
  sourceState?: SourceState;
  limitState?: LimitState;
  reservationState?: ReservationState;
  settlementState?: SettlementState;
  outcome?: LogOutcome;
  tariffId?: string;
  latencyBucket?: string;
  retryCount?: EvaluationRetryCount;
  failureClass?: string;
}

/** Required product metrics. */
export const METRIC_NAMES = [
  "readiness_blocks",
  "capture_before_readiness_rejections",
  "active_sessions",
  "cutoffs",
  "stale_acquisition_disposals",
  "stuck_reservations",
  "settlement_latency",
  "recovery_outcomes",
  "relay_terminations",
  "evaluation_retries",
  "invalid_evidence",
  "redaction_rejections",
  "retention_expiries",
] as const;
export type MetricName = (typeof METRIC_NAMES)[number];

/* -------------------------------------------------------------------------- */
/* Seam interfaces                                                            */
/* -------------------------------------------------------------------------- */

/** Injected deterministic server clock; browser clocks are never authoritative. */
export interface Clock {
  nowServer(): Date;
}

/** Expected provider binding supplied by the readiness caller when available. */
export interface ReadinessBindingContext {
  organizationId: string;
  projectId: string;
  modelId: string;
  transport: string;
}

export interface ReadinessVerifyInput {
  durationMinutes: DurationMinutes;
  serverNow: Date;
  bindingContext?: ReadinessBindingContext;
}

/** A1 implements; B1 and I0 consume without reinterpretation. */
export interface ReadinessVerifier {
  verify(input: ReadinessVerifyInput): ReadinessDecision;
}

/** Server-authoritative lifecycle transitions that rotate or revoke chain authority. */
export type SystemTransitionRequest =
  | { type: "cutoff"; serverNow: Date }
  | { type: "revocation"; serverNow: Date; reason: string }
  | { type: "usage"; serverNow: Date; usageEvent: ProviderUsageEvent }
  | { type: "expiry"; serverNow: Date };

/** B1 implements atomically; client-originated mutations require submitted capabilities. */
export interface SessionAuthority {
  create(request: SessionCreationRequest): Promise<SessionCreationResponse>;
  command(sessionId: SessionId, request: SessionCommandRequest): Promise<SessionCommandResponse>;
  recover(sessionId: SessionId, recoveryCookie: string): Promise<RecoveryResponse>;
  snapshot(sessionId: SessionId, sessionCookie: string): Promise<SnapshotResponse>;
  systemTransition(
    sessionId: SessionId,
    transition: SystemTransitionRequest,
  ): Promise<SessionState>;
  authorizeEvaluation(
    sessionId: SessionId,
    capability: CapabilityValue,
  ): Promise<SessionState>;
}

/** Genuine, enabled participant activation evidence for capture initiation. */
export interface CaptureActivation {
  /** `Event.isTrusted` of the initiating browser event; synthetic activation is rejected. */
  trusted: boolean;
  /** Browser-reported active user activation; disabled activation is rejected. */
  userActivationActive: boolean;
}

export interface CaptureBeginResult {
  source: SourceKind;
  state: SourceState;
  authorizationGeneration: AuthorizationGeneration;
  /** True when a resolved acquisition failed revalidation and every returned track was stopped. */
  staleDisposed: boolean;
}

/** B1 client library; captures a generation before the browser API call and revalidates atomically. */
export interface CaptureController {
  begin(
    source: SourceKind,
    activation: CaptureActivation,
    authorizationGeneration: AuthorizationGeneration,
    selectionRevision: number,
  ): Promise<CaptureBeginResult>;
  stop(source: SourceKind): void;
  stopAll(): void;
}

export interface ProviderOpenRequest {
  sessionId: SessionId;
  modalities: Modality[];
}

export interface ProviderTransportSession {
  providerSessionId: string;
  connectionState: ConnectionState;
}

export interface ProviderTransportRelayResult {
  accepted: boolean;
  connectionState: ConnectionState;
}

/**
 * Structural provider transport injection boundary. Production transports and
 * tests implementing this shape are injected into `createProviderAdapter`.
 */
export interface ProviderTransport {
  open(request: ProviderOpenRequest): Promise<ProviderTransportSession>;
  relay(
    session: ProviderTransportSession,
    envelope: RelayEnvelope,
  ): Promise<ProviderTransportRelayResult>;
  close(session: ProviderTransportSession): Promise<void>;
  observeUsage(session: ProviderTransportSession): Promise<ProviderUsageEvent[]>;
}

/** Server-only provider adapter; exposes readiness verification, transport, and usage observation. */
export interface ProviderAdapter {
  readonly profile: RuntimeProfile;
  verifyReadiness(input: ReadinessVerifyInput): ReadinessDecision;
  open(request: ProviderOpenRequest): Promise<ProviderTransportSession>;
  relay(
    session: ProviderTransportSession,
    envelope: RelayEnvelope,
  ): Promise<ProviderTransportRelayResult>;
  close(session: ProviderTransportSession): Promise<void>;
  observeUsage(session: ProviderTransportSession): Promise<ProviderUsageEvent[]>;
}

/** Explicit runtime-profile adapter construction; production cannot silently select the test adapter. */
export type CreateProviderAdapter = (
  profile: RuntimeProfile,
  transport: ProviderTransport,
) => ProviderAdapter;

/** B1 implements; enforces session/generation/source/phase checks and clears buffers. */
export interface RelayGateway {
  accept(
    sessionId: SessionId,
    authorizationGeneration: AuthorizationGeneration,
    envelope: RelayEnvelope,
  ): Promise<RelayAcceptedResponse>;
}

/** B1 implements; accepts only server-observed supported provider usage events. */
export interface UsageSink {
  accept(event: ProviderUsageEvent): Promise<LedgerEntry>;
}

/** C1 implements source-specific validity, same-session ownership, expiry, and transmission proof. */
export interface EvidenceStore {
  validateAndAppend(request: EvidenceAppendRequest): Promise<EvidenceRecord>;
}

export type SettledOrReleasedSession = SessionRecord & {
  settlementState: Extract<SettlementState, "settled" | "released">;
};

/** C1 implements evaluation over a settled or released session and its evidence. */
export interface Evaluator {
  evaluate(
    session: SettledOrReleasedSession,
    evidence: EvidenceRecord[],
  ): Promise<ReportRecord>;
}

export interface FairnessValidationResult {
  valid: boolean;
  violations: string[];
}

/** C1 implements; rejects protected dimensions, identity proxies, and optional-source absence signals. */
export interface FairnessGuard {
  validate(report: ReportRecord): FairnessValidationResult;
}

export interface RetentionSweepResult {
  expiredEvidence: number;
  expiredReports: number;
  expiredOperationalRecords: number;
}

/** C1 implements deterministic, idempotent, retry-safe expiry. */
export interface RetentionScheduler {
  sweep(serverNow: Date): Promise<RetentionSweepResult>;
}

/** C1 implements allowlist-only structured logging. */
export interface Logger {
  log(event: AllowedLogEvent): void;
}

/** C1 implements required product metrics. */
export interface Metrics {
  record(name: MetricName, value: number): void;
}
