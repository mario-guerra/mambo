/**
 * Rehearsal v5 — session module public surface (MAMBO-57569-03-F2).
 *
 * Exports the server-authoritative session authority, the injected scheduler
 * and rate buckets, the settlement and active-transition rules, and the
 * current-readiness gate. Contract symbols (`SessionAuthority`, `SessionState`,
 * `ReadinessVerifier`, `ReadinessDecision`, `Evaluator`, `Logger`, `Metrics`,
 * `ProviderUsageEvent`, `Phase`) are imported verbatim from `lib/contracts`;
 * no seam type is redeclared here.
 */

export {
  SessionAuthorityError,
  apiFailure,
  isSessionAuthorityError,
} from "./errors";
export { SessionAuthorityService, createSessionAuthority } from "./authority";
export type {
  EvidenceReader,
  RelayEnvelopeDecision,
  SessionAuthorityOptions,
  SessionCreationOutcome,
  SessionEvaluationResult,
  SessionReleaseResult,
  SettlementFinalizationResult,
} from "./authority";
export { ManualScheduler, TimerScheduler } from "./scheduler";
export type { ScheduledTask, Scheduler } from "./scheduler";
export { RateBuckets, TokenBucket } from "./rate-buckets";
export type { RateBucketsOptions } from "./rate-buckets";
export {
  RELEASE_REJECTION_REASONS,
  SETTLEMENT_BLOCK_REASONS,
  SETTLEMENT_DEADLINE_MS,
  decideSettlement,
  evaluateReleaseEligibility,
} from "./settlement";
export type {
  ReleaseEligibility,
  ReleaseEligibilityInput,
  ReleaseRejectionReason,
  SettlementAccounting,
  SettlementBlockReason,
  SettlementDecision,
} from "./settlement";
export {
  RELAY_ENVELOPE_REJECTION_REASONS,
  evaluateRelayEnvelope,
} from "./active-transition";
export type {
  RelayEnvelopeGateInput,
  RelayEnvelopeGateResult,
  RelayEnvelopeRejectionReason,
} from "./active-transition";
export { isCurrentReadinessDecision } from "./readiness-gate";
