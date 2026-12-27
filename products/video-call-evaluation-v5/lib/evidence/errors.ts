/**
 * Typed failure surface for `EvidenceStore` validation (C1, MAMBO-57569-04).
 *
 * The contract seam returns a validated `EvidenceRecord`; invalid evidence is
 * therefore rejected by throwing an `EvidenceValidationError`. Every rejection
 * carries a closed `reason` discriminator for the invalid evidence class and a
 * contract `ErrorCode` imported verbatim from `lib/contracts/index.ts`.
 */

import type { ErrorCode, SessionId } from "../contracts";

/** Closed set of evidence rejection classes owned by the C1 evidence store. */
export const EVIDENCE_VALIDATION_REASONS = [
  "malformed",
  "unsupported_kind",
  "cross_session",
  "unavailable_source",
  "unauthorized_source",
  "ungrounded",
  "missing_visual_proof",
  "invalid_visual_proof",
  "expired",
] as const;
export type EvidenceValidationReason =
  (typeof EVIDENCE_VALIDATION_REASONS)[number];

/**
 * Contract `ErrorCode` reported for each rejection class. The mapping uses only
 * members of the closed `ErrorCode` tuple: unsupported or malformed input is
 * `malformed_request`, ownership/authorization violations are
 * `invalid_capability`, an ungrounded session is `session_not_found`, a
 * rejected transmission proof is `relay_rejected`, and expired evidence is
 * `session_expired`.
 */
export const EVIDENCE_REASON_ERROR_CODES = {
  malformed: "malformed_request",
  unsupported_kind: "malformed_request",
  cross_session: "invalid_capability",
  unavailable_source: "malformed_request",
  unauthorized_source: "invalid_capability",
  ungrounded: "session_not_found",
  missing_visual_proof: "malformed_request",
  invalid_visual_proof: "relay_rejected",
  expired: "session_expired",
} as const satisfies Record<EvidenceValidationReason, ErrorCode>;

export interface EvidenceValidationErrorOptions {
  sessionId?: SessionId | null;
  cause?: unknown;
}

/** Typed failure raised for every rejected evidence draft or record. */
export class EvidenceValidationError extends Error {
  readonly reason: EvidenceValidationReason;
  readonly code: ErrorCode;
  readonly sessionId: SessionId | null;

  constructor(
    reason: EvidenceValidationReason,
    message: string,
    options: EvidenceValidationErrorOptions = {},
  ) {
    super(
      message,
      options.cause === undefined ? undefined : { cause: options.cause },
    );
    this.name = "EvidenceValidationError";
    this.reason = reason;
    this.code = EVIDENCE_REASON_ERROR_CODES[reason];
    this.sessionId = options.sessionId ?? null;
  }
}

export function isEvidenceValidationError(
  value: unknown,
): value is EvidenceValidationError {
  return value instanceof EvidenceValidationError;
}
