/**
 * Shared compile-time contracts for the rehearsal v4 product.
 *
 * Every contract is declared in one place so route handlers, state machines
 * and tests compile against the same schema versions and closed vocabularies.
 * This module intentionally contains no runtime domain behavior; `noopLog` is
 * the only runtime export and the C0 no-op observability seam.
 */

export type ReadinessSchemaVersion = "readiness.v1";
export type SessionSchemaVersion = "session.v1";
export type RelaySchemaVersion = "relay.v1";
export type UsageSchemaVersion = "usage.v1";
export type EvidenceSchemaVersion = "evidence.v1";
export type ReportSchemaVersion = "report.v1";

export type ReadinessRequest = {
  schema_version: ReadinessSchemaVersion;
  durationMinutes: 5 | 10 | 15;
};

export type ReadinessState = "supported" | "blocked";

export type ReadinessReason =
  | "READINESS_SUPPORTED"
  | "SIG_INVALID"
  | "BINDING_MISMATCH"
  | "PRIVACY_POSTURE_UNSUPPORTED"
  | "CAPABILITY_UNSUPPORTED"
  | "ISSUE_TIME_FUTURE_SKEW"
  | "AGE_EXCEEDS_24H"
  | "EXPIRY_INSUFFICIENT"
  | "WINDOW_EXCEEDS_REMAINING_FRESHNESS"
  | "REVOKED"
  | "CONFIG_UNVERIFIABLE"
  | "MALFORMED_INPUT";

export type ReadinessDecision = {
  schema_version: ReadinessSchemaVersion;
  decisionId: string;
  state: ReadinessState;
  capturePermitted: boolean;
  reasonCodes: ReadinessReason[];
  evaluatedAt: string;
  validUntil: string;
  window: { durationMinutes: 5 | 10 | 15; settlementGraceMinutes: 5 };
  binding: {
    org: string;
    project: string;
    model: string;
    transportContract: string;
  };
  providerPosture: { summary: string };
  policyVersion: string;
};

export type CreateSessionRequest = {
  schema_version: SessionSchemaVersion;
  durationMinutes: 5 | 10 | 15;
  spendCapDollars: 1 | 2 | 3 | 4 | 5;
  presetId?: string;
  topic: string;
  sourceSelection: { camera: boolean; screen: boolean };
};

export type CreateSessionResponse = {
  schema_version: SessionSchemaVersion;
  sessionId: string;
  phase: "admitted";
  bounds: { durationMinutes: 5 | 10 | 15; spendCapDollars: 1 | 2 | 3 | 4 | 5 };
  capability: string;
  capabilityExpiresAt: string;
  readiness: ReadinessDecision;
  limits: LimitView;
};

export type LifecycleAction =
  | "start"
  | "end"
  | "request_evaluation"
  | "retry_evaluation";

export type LifecycleMutationRequest = {
  schema_version: SessionSchemaVersion;
  capability: string;
  action: LifecycleAction;
  sourceReport?: {
    microphone: SourceState;
    camera?: SourceState;
    screen?: SourceState;
  };
};

export type LifecycleMutationResponse = {
  schema_version: SessionSchemaVersion;
  phase: Phase;
  successor: string | null;
  limits: LimitView;
  settlementState: SettlementState;
  allowedNextActions: LifecycleAction[];
};

export type Phase =
  | "admitted"
  | "active"
  | "ending"
  | "settling"
  | "settled"
  | "released"
  | "unsettled"
  | "evaluating"
  | "evaluation_failed"
  | "report_ready"
  | "expired"
  | "lost";

export type SettlementState =
  | "none"
  | "pending"
  | "settled"
  | "released"
  | "blocked_unsettled";

export type LimitView = {
  elapsedSeconds: number;
  durationSeconds: number;
  trustedSpendDollars: string;
  spendCapDollars: string;
  inFlightAttributableDollars: string;
  warning: "none" | "time" | "spend" | "both";
  cutoffReached: boolean;
};

export type SourceState =
  | "not_requested"
  | "requesting"
  | "active"
  | "denied"
  | "ended"
  | "unavailable"
  | "blocked";

export type RecoveryView = {
  schema_version: SessionSchemaVersion;
  phase: Phase;
  headCapability: string | null;
  chainEpoch: number;
  bounds: { durationMinutes: 5 | 10 | 15; spendCapDollars: 1 | 2 | 3 | 4 | 5 };
  limits: LimitView;
  settlementState: SettlementState;
  readinessState: ReadinessState;
  retryCount: number;
  expiresAt: string;
  allowedNextActions: LifecycleAction[];
};

export type SessionSnapshot = {
  schema_version: SessionSchemaVersion;
  phase: Phase;
  chainEpoch: number;
  bounds: { durationMinutes: 5 | 10 | 15; spendCapDollars: 1 | 2 | 3 | 4 | 5 };
  limits: LimitView;
  settlementState: SettlementState;
  readinessState: ReadinessState;
  retryCount: number;
  expiresAt: string;
  allowedNextActions: LifecycleAction[];
};

export type RelayKind = "audio" | "visual";

export type RelaySource = "microphone" | "camera" | "screen";

export type RelayEnvelope = {
  schema_version: RelaySchemaVersion;
  authorizationGeneration: number;
  kind: RelayKind;
  source: RelaySource;
  sequence: number;
  capturedAtServerMonotonicHint?: never;
  payload: Uint8Array;
};

export type ProviderUsageEvent = {
  schema_version: UsageSchemaVersion;
  providerEventId: string;
  sessionId: string;
  modality: "audio_in" | "audio_out" | "visual_in";
  quantity: number;
  tariffId: string;
  observedAt: string;
};

export type LedgerEntry = {
  entryId: string;
  sessionId: string;
  modality: string;
  tariffId: string;
  tariffDate: string;
  quantity: number;
  chargeCents: number;
  sourceEventId: string;
  createdAt: string;
};

export type EvidenceKind =
  | "statement_summary"
  | "event"
  | "visual_observation";

export type EvidenceRecord = {
  schema_version: EvidenceSchemaVersion;
  evidenceId: string;
  sessionId: string;
  kind: EvidenceKind;
  sourceEventRef: string;
  sourceAuthorizationRef?: string;
  transmissionProofRef?: string;
  redactedSummary: string;
  createdAt: string;
  expiresAt: string;
};

export type ReportItemKind = "observation" | "coaching_item" | "next_action";

export type ReportItem = {
  itemId: string;
  kind: ReportItemKind;
  text: string;
  evidenceIds: string[];
};

export type Report = {
  schema_version: ReportSchemaVersion;
  reportId: string;
  sessionId: string;
  createdAt: string;
  expiresAt: string;
  strengths: ReportItem[];
  opportunities: ReportItem[];
  nextActions: ReportItem[];
  limitations: string[];
  fairnessBoundary: string;
  rehearsalDisclaimer: string;
  retryCount: number;
};

export type ErrorCode =
  | "READINESS_BLOCKED"
  | "CAPABILITY_MALFORMED"
  | "CAPABILITY_CONSUMED"
  | "CAPABILITY_EXPIRED"
  | "CAPABILITY_REVOKED"
  | "CAPABILITY_CROSS_SESSION"
  | "CAPABILITY_SUPERSEDED"
  | "ILLEGAL_TRANSITION"
  | "SESSION_NOT_FOUND"
  | "SESSION_EXPIRED"
  | "SESSION_LOST"
  | "RECOVERY_AUTH_INVALID"
  | "RECOVERY_RATE_LIMITED"
  | "SETTLEMENT_PENDING"
  | "USAGE_UNSUPPORTED"
  | "USAGE_MALFORMED"
  | "USAGE_UNATTRIBUTABLE"
  | "EVALUATION_PREREQ_UNSETTLED"
  | "EVALUATION_SUCCESSION_REQUIRED"
  | "EVALUATION_RETRY_EXHAUSTED"
  | "EVIDENCE_INVALID"
  | "REPORT_EXPIRED"
  | "RELAY_GENERATION_STALE"
  | "RELAY_SESSION_INACTIVE"
  | "RELAY_READINESS_INVALID"
  | "RELAY_SOURCE_INELIGIBLE"
  | "RELAY_ENVELOPE_INVALID"
  | "RATE_LIMITED"
  | "MALFORMED_INPUT";

export type MetricName =
  | "readiness_blocks_total"
  | "capture_before_readiness_rejections_total"
  | "active_sessions_gauge"
  | "cutoffs_total"
  | "stale_acquisition_disposals_total"
  | "stuck_reservations_total"
  | "settlement_latency_seconds"
  | "recovery_outcomes_total"
  | "relay_terminations_total"
  | "evaluation_retries_total"
  | "invalid_evidence_total"
  | "redaction_rejections_total"
  | "retention_expiries_total";

export type MetricUnit = "count" | "seconds";

export type AllowlistedMetricLabels = {
  reason?: string;
  trigger?: "time" | "spend";
  cause?: string;
  outcome?: string;
  result?: string;
  class?: string;
};

export type AllowlistedLogField =
  | "event_name"
  | "session_correlation_id"
  | "server_timestamp"
  | "phase"
  | "readiness_state"
  | "source_state"
  | "limit_state"
  | "reservation_state"
  | "settlement_state"
  | "outcome"
  | "tariff_id"
  | "latency_bucket"
  | "retry_count"
  | "redacted_failure_class";

export type AllowlistedLogEvent = {
  event_name: string;
  session_correlation_id?: string;
  server_timestamp: string;
  phase?: Phase;
  readiness_state?: ReadinessState;
  source_state?: SourceState;
  limit_state?: string;
  reservation_state?: string;
  settlement_state?: SettlementState;
  outcome?: string;
  tariff_id?: string;
  latency_bucket?: string;
  retry_count?: number;
  redacted_failure_class?: string;
};

/**
 * C0 no-op observability seam. Accepts only allowlisted structured-log fields
 * at compile time and performs no I/O, console output, or telemetry.
 */
export function noopLog(event: AllowlistedLogEvent): void {
  void event;
}
