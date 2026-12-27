/**
 * Rehearsal v5 — current-readiness gate (MAMBO-57569-03-F2).
 *
 * The frozen `ReadinessVerifier` seam is consumed verbatim; this module only
 * decides whether a returned `ReadinessDecision` is current at server time for
 * the selected duration plus the settlement grace. No readiness predicate is
 * reinterpreted and no permissive fallback exists: a missing, malformed,
 * blocked, stale, or short-freshness decision fails closed.
 */

import {
  READINESS_FUTURE_SKEW_LIMIT_SECONDS,
  SETTLEMENT_GRACE_SECONDS,
} from "../contracts";
import type { DurationMinutes, ReadinessDecision } from "../contracts";

/**
 * True only when `decision` permits capture for the selected duration plus the
 * settlement grace and remains fresh at `serverNow`.
 */
export function isCurrentReadinessDecision(
  decision: ReadinessDecision | unknown,
  durationMinutes: DurationMinutes,
  serverNow: Date,
): boolean {
  if (typeof decision !== "object" || decision === null) {
    return false;
  }
  if (!(serverNow instanceof Date) || Number.isNaN(serverNow.getTime())) {
    return false;
  }
  const value = decision as {
    capturePermitted?: unknown;
    reason?: unknown;
    checkedAtServer?: unknown;
    validUntilServer?: unknown;
    operatingWindowSeconds?: unknown;
  };
  if (
    value.capturePermitted !== true ||
    value.reason !== "supported" ||
    typeof value.checkedAtServer !== "string" ||
    typeof value.validUntilServer !== "string" ||
    typeof value.operatingWindowSeconds !== "number" ||
    !Number.isFinite(value.operatingWindowSeconds)
  ) {
    return false;
  }

  const requiredWindowSeconds =
    durationMinutes * 60 + SETTLEMENT_GRACE_SECONDS;
  if (value.operatingWindowSeconds < requiredWindowSeconds) {
    return false;
  }

  const checkedAtMs = Date.parse(value.checkedAtServer);
  const validUntilMs = Date.parse(value.validUntilServer);
  if (!Number.isFinite(checkedAtMs) || !Number.isFinite(validUntilMs)) {
    return false;
  }
  const nowMs = serverNow.getTime();
  if (checkedAtMs > nowMs + READINESS_FUTURE_SKEW_LIMIT_SECONDS * 1000) {
    return false;
  }
  if (validUntilMs - checkedAtMs < requiredWindowSeconds * 1000) {
    return false;
  }
  if (validUntilMs - nowMs < requiredWindowSeconds * 1000) {
    return false;
  }
  return true;
}
