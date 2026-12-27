/**
 * Rehearsal v5 — settlement and explicit release rules (MAMBO-57569-03-F2).
 *
 * Settlement has a 300-second deadline after ending (`SETTLEMENT_GRACE_SECONDS`).
 * It completes as `settled` only when final supported provider accounting is
 * present; missing, malformed, unsupported, or unattributable usage leaves the
 * reservation unsettled as `blocked_unsettled`. Explicit release is limited to
 * sessions with zero relay envelopes and zero observed provider usage, and a
 * `blocked_unsettled` reservation is never silently released.
 */

import { SETTLEMENT_GRACE_SECONDS } from "../contracts";
import type { SettlementState } from "../contracts";

/** Settlement deadline after ending, in milliseconds. */
export const SETTLEMENT_DEADLINE_MS = SETTLEMENT_GRACE_SECONDS * 1000;

/** Accounting facts consulted when settlement finalizes. */
export interface SettlementAccounting {
  /** Accepted (supported, attributable) provider usage entries. */
  readonly acceptedUsageEntries: number;
  /** True when malformed, unsupported, or unattributable usage was observed. */
  readonly unsupportedUsageObserved: boolean;
}

/** Closed reasons why settlement ends blocked. */
export const SETTLEMENT_BLOCK_REASONS = [
  "missing_usage",
  "unsupported_usage",
] as const;
export type SettlementBlockReason =
  (typeof SETTLEMENT_BLOCK_REASONS)[number];

export type SettlementDecision =
  | { readonly outcome: "settled" }
  | { readonly outcome: "blocked_unsettled"; readonly reason: SettlementBlockReason };

/**
 * Pure settlement decision. Final supported provider accounting is required:
 * unsupported usage always blocks, and absent usage is missing accounting and
 * therefore blocks as well.
 */
export function decideSettlement(
  accounting: SettlementAccounting,
): SettlementDecision {
  if (typeof accounting !== "object" || accounting === null) {
    throw new TypeError("Settlement accounting must be an object");
  }
  const { acceptedUsageEntries, unsupportedUsageObserved } = accounting;
  if (!Number.isSafeInteger(acceptedUsageEntries) || acceptedUsageEntries < 0) {
    throw new RangeError(
      "Settlement acceptedUsageEntries must be a non-negative integer",
    );
  }
  if (typeof unsupportedUsageObserved !== "boolean") {
    throw new TypeError(
      "Settlement unsupportedUsageObserved must be a boolean",
    );
  }
  if (unsupportedUsageObserved) {
    return { outcome: "blocked_unsettled", reason: "unsupported_usage" };
  }
  if (acceptedUsageEntries === 0) {
    return { outcome: "blocked_unsettled", reason: "missing_usage" };
  }
  return { outcome: "settled" };
}

/** Closed reasons why explicit release is refused. */
export const RELEASE_REJECTION_REASONS = [
  "not_settling",
  "settlement_blocked",
  "relay_envelopes_present",
  "provider_usage_present",
] as const;
export type ReleaseRejectionReason =
  (typeof RELEASE_REJECTION_REASONS)[number];

export interface ReleaseEligibilityInput {
  readonly settlementState: SettlementState;
  readonly relayEnvelopeCount: number;
  readonly providerUsageObserved: boolean;
}

export type ReleaseEligibility =
  | { readonly ok: true }
  | { readonly ok: false; readonly reason: ReleaseRejectionReason };

/**
 * Pure explicit-release eligibility check. Release is available only while a
 * session is settling and only when no relay envelope was ever accepted and no
 * provider usage was ever observed. `blocked_unsettled` is terminal and is
 * never released.
 */
export function evaluateReleaseEligibility(
  input: ReleaseEligibilityInput,
): ReleaseEligibility {
  if (typeof input !== "object" || input === null) {
    throw new TypeError("Release eligibility input must be an object");
  }
  const { settlementState, relayEnvelopeCount, providerUsageObserved } = input;
  if (!Number.isSafeInteger(relayEnvelopeCount) || relayEnvelopeCount < 0) {
    throw new RangeError(
      "Release relayEnvelopeCount must be a non-negative integer",
    );
  }
  if (settlementState === "blocked_unsettled") {
    return { ok: false, reason: "settlement_blocked" };
  }
  if (settlementState !== "settling") {
    return { ok: false, reason: "not_settling" };
  }
  if (relayEnvelopeCount > 0) {
    return { ok: false, reason: "relay_envelopes_present" };
  }
  if (providerUsageObserved) {
    return { ok: false, reason: "provider_usage_present" };
  }
  return { ok: true };
}
