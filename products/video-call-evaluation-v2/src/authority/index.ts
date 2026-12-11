import "server-only";

/**
 * Public surface of the session-authority domain boundary
 * (MAMBO-7528-02-01). This is the ONLY module routes and other consumers
 * may import from to reach authority state; `src/authority/state.ts` (the
 * module that actually holds the `globalThis` singleton and the mutable
 * session map) is never re-exported here, and nothing outside this
 * directory ever imports it directly -- see state.ts's own header comment.
 */

export {
  LIFECYCLE_STATES,
  TERMINAL_LIFECYCLE_STATES,
  isTerminalLifecycleState,
  PERMITTED_TRANSITIONS,
  CAPABILITY_ACTIONS,
  DRAIN_ACTIONS,
  CHARGEABLE_ACTIONS,
  CHARGEABLE_ACTION_LIFECYCLE,
  MAX_CAPABILITY_LIFETIME_MS,
  DEFAULT_CAPABILITY_LIFETIME_MS,
  DENIAL_REASONS,
  FLUSH_DENIAL_REASONS,
  sessionIdSchema,
  lifecycleStateSchema,
  capabilityActionSchema,
  expiresAtMsSchema,
  operationIdSchema,
  idempotencyKeySchema,
  capabilityTokenSchema,
  capabilityRecordSchema,
  redactedCapabilitySchema,
  redactCapability,
  denialReasonSchema,
  flushDenialReasonSchema,
} from "./schemas";
export type {
  SessionId,
  LifecycleState,
  CapabilityAction,
  ExpiresAtMs,
  OperationId,
  IdempotencyKey,
  CapabilityToken,
  CapabilitySource,
  CapabilityRecord,
  RedactedCapability,
  DenialReason,
  FlushDenialReason,
} from "./schemas";

export type { Clock } from "./clock";
export { systemClock, createManualClock } from "./clock";

export type { RandomSource } from "./randomSource";
export { systemRandomSource } from "./randomSource";

export { initializeAuthorityState as initializeAuthority, __resetAuthorityStateForTests, __isSingletonOmittedForTests } from "./state";

export { createSession } from "./session";
export type { CreateSessionResult } from "./session";

export { transition, getLifecycle } from "./lifecycle";
export type { TransitionResult, GetLifecycleResult } from "./lifecycle";

export {
  issueCapability,
  authorize,
  authorizePrimaryMint,
  authorizeFallbackMint,
  authorizeEvaluation,
  authorizeRecordUsage,
  authorizeRecordEvidence,
  authorizeSettleOutstandingReservation,
  authorizeReleaseOutstandingReservation,
  getActiveCapabilityActions,
} from "./capabilities";
export type { IssueCapabilityResult, AuthorizationResult, ActiveCapabilityActionsResult } from "./capabilities";

export { recordPrimaryMintOutcome, recordServerObservedSdpNegotiationFailure, isFallbackEligible } from "./fallback";
export type { RecordResult, FallbackEligibilityResult } from "./fallback";

export { getOrCreateOperationRecord } from "./operations";
export type { OperationRecordResult } from "./operations";

export { authorizeFlushComplete, completeFlushOperation } from "./flush";
export type { FlushAuthorizationResult, FlushCompletionOutcome, FlushCompletionResult } from "./flush";

export { getDiagnosticsSnapshot } from "./diagnostics";
export type { DiagnosticsSnapshotResult } from "./diagnostics";
