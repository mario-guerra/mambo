/**
 * Typed failure surface for the C1 retention sweep
 * (MAMBO-57569-04-C1RETENTION).
 *
 * The retention sweep has no participant-facing API error envelope. Invalid
 * sweep input or a malformed stored record therefore fails closed by
 * rejecting with a `RetentionError` carrying a closed `reason` discriminator
 * rather than silently skipping a record that could outlive its ceiling.
 */

/** Closed set of retention sweep failure classes. */
export const RETENTION_ERROR_REASONS = [
  "malformed_server_now",
  "malformed_record",
  "malformed_store",
] as const;
export type RetentionErrorReason = (typeof RETENTION_ERROR_REASONS)[number];

export interface RetentionErrorOptions {
  cause?: unknown;
}

/** Typed failure raised when a retention sweep cannot safely select records. */
export class RetentionError extends Error {
  readonly reason: RetentionErrorReason;

  constructor(
    reason: RetentionErrorReason,
    message: string,
    options: RetentionErrorOptions = {},
  ) {
    super(
      message,
      options.cause === undefined ? undefined : { cause: options.cause },
    );
    this.name = "RetentionError";
    this.reason = reason;
  }
}

export function isRetentionError(value: unknown): value is RetentionError {
  return value instanceof RetentionError;
}
