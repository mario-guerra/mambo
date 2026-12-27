/**
 * C1 observability module public surface
 * (MAMBO-57569-04-C1OBSERVABILITY).
 */

export {
  OBSERVABILITY_ERROR_REASONS,
  ObservabilityError,
  isObservabilityError,
} from "./errors";
export type { ObservabilityErrorReason } from "./errors";
export {
  ALLOWLISTED_LOG_FIELDS,
  AllowlistLogger,
  InMemoryLogSink,
  REDACTED_EVENT_NAME,
  REDACTED_FAILURE_CLASS,
  REDACTED_SESSION_CORRELATION_ID,
  createAllowlistLogger,
} from "./logger";
export type {
  AllowedLogField,
  AllowlistLoggerOptions,
  LogSink,
} from "./logger";
export {
  InMemoryMetrics,
  createInMemoryMetrics,
} from "./metrics";
export type { MetricSample, MetricsSnapshot } from "./metrics";
