/**
 * Typed failure surface for observability input validation
 * (MAMBO-57569-04-C1OBSERVABILITY).
 *
 * `Logger.log` never throws for a rejected log event: it drops the event,
 * emits a redacted failure record, and increments `redaction_rejections`.
 * `Metrics.record` records into a closed metric set, so a runtime name or
 * value outside that set fails closed with an `ObservabilityError` that
 * carries a closed `reason` discriminator and leaves sink state unchanged.
 */

/** Closed set of observability rejection classes. */
export const OBSERVABILITY_ERROR_REASONS = [
  "unknown_metric",
  "invalid_metric_value",
] as const;
export type ObservabilityErrorReason =
  (typeof OBSERVABILITY_ERROR_REASONS)[number];

export interface ObservabilityErrorOptions {
  cause?: unknown;
}

/** Typed failure raised when a metric record cannot be accepted. */
export class ObservabilityError extends Error {
  readonly reason: ObservabilityErrorReason;

  constructor(
    reason: ObservabilityErrorReason,
    message: string,
    options: ObservabilityErrorOptions = {},
  ) {
    super(
      message,
      options.cause === undefined ? undefined : { cause: options.cause },
    );
    this.name = "ObservabilityError";
    this.reason = reason;
  }
}

export function isObservabilityError(
  value: unknown,
): value is ObservabilityError {
  return value instanceof ObservabilityError;
}
