/**
 * Typed failure surface for the C1 evaluation seam (MAMBO-57569-04-C1EVALUATION).
 *
 * The contract seam `Evaluator.evaluate` returns a grounded `ReportRecord`;
 * rejected evaluations therefore throw an `EvaluationError`. Every rejection
 * carries a closed `reason` discriminator, a contract `ErrorCode` imported
 * verbatim from `lib/contracts/index.ts`, and — for fairness rejections — a
 * redacted `failureClass` that never echoes report or evidence text.
 */

import type { ErrorCode, SessionId } from "../contracts";
import type { FairnessFailureClass } from "./fairness";

/** Closed set of evaluation rejection classes owned by the evaluation seam. */
export const EVALUATION_FAILURE_REASONS = [
  "malformed",
  "not_settled",
  "session_expired",
  "retry_limit_reached",
  "invalid_evidence_kind",
  "evidence_cross_session",
  "evidence_expired",
  "ungrounded_item",
  "invalid_item_kind",
  "fairness_violation",
  "report_expired",
  "report_immutable",
] as const;
export type EvaluationFailureReason =
  (typeof EVALUATION_FAILURE_REASONS)[number];

/**
 * Contract `ErrorCode` reported for each rejection class. The mapping uses
 * only members of the closed `ErrorCode` tuple: a settlement prerequisite
 * failure is `evaluation_not_authorized`, an exhausted retry budget is
 * `retry_limit_reached`, an expired session/evidence/report is
 * `session_expired`/`report_expired`, a cross-session reference is
 * `invalid_capability`, and malformed/unsafe report content is
 * `malformed_request`.
 */
export const EVALUATION_REASON_ERROR_CODES = {
  malformed: "malformed_request",
  not_settled: "evaluation_not_authorized",
  session_expired: "session_expired",
  retry_limit_reached: "retry_limit_reached",
  invalid_evidence_kind: "malformed_request",
  evidence_cross_session: "invalid_capability",
  evidence_expired: "session_expired",
  ungrounded_item: "malformed_request",
  invalid_item_kind: "malformed_request",
  fairness_violation: "malformed_request",
  report_expired: "report_expired",
  report_immutable: "malformed_request",
} as const satisfies Record<EvaluationFailureReason, ErrorCode>;

export interface EvaluationErrorOptions {
  sessionId?: SessionId | null;
  /** Redacted failure class, present only for fairness rejections. */
  failureClass?: FairnessFailureClass | null;
  cause?: unknown;
}

/** Typed failure raised for every rejected evaluation or report operation. */
export class EvaluationError extends Error {
  readonly reason: EvaluationFailureReason;
  readonly code: ErrorCode;
  readonly failureClass: FairnessFailureClass | null;
  readonly sessionId: SessionId | null;

  constructor(
    reason: EvaluationFailureReason,
    message: string,
    options: EvaluationErrorOptions = {},
  ) {
    super(
      message,
      options.cause === undefined ? undefined : { cause: options.cause },
    );
    this.name = "EvaluationError";
    this.reason = reason;
    this.code = EVALUATION_REASON_ERROR_CODES[reason];
    this.failureClass = options.failureClass ?? null;
    this.sessionId = options.sessionId ?? null;
  }
}

export function isEvaluationError(value: unknown): value is EvaluationError {
  return value instanceof EvaluationError;
}
