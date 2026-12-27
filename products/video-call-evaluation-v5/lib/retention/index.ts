/**
 * C1 retention module public surface (MAMBO-57569-04-C1RETENTION).
 */

export {
  RETENTION_ERROR_REASONS,
  RetentionError,
  isRetentionError,
} from "./errors";
export type { RetentionErrorReason } from "./errors";
export {
  EVIDENCE_TTL_MS,
  OPERATIONAL_RECORD_TTL_MS,
  REPORT_TTL_MS,
  isEvidenceExpired,
  isOperationalRecordExpired,
  isReportExpired,
  parseRetentionServerNow,
} from "./expiry";
export {
  InMemoryRetentionRecordStore,
  createEvidenceRetentionStore,
  createOperationalRecordRetentionStore,
  createReportRetentionStore,
} from "./store";
export type {
  EvidenceRetentionStore,
  InMemoryRetentionRecordStoreOptions,
  OperationalRecordRetentionStore,
  ReportRetentionStore,
  RetentionRecordStore,
} from "./store";
export {
  DefaultRetentionScheduler,
  createRetentionScheduler,
  selectExpiredRecordIds,
} from "./scheduler";
export type { RetentionSchedulerDependencies } from "./scheduler";
