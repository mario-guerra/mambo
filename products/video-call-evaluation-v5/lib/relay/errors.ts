/**
 * Rehearsal v5 — relay gateway failures (MAMBO-57569-03-F3).
 *
 * The frozen `RelayGateway` seam resolves only with `RelayAcceptedResponse`;
 * every rejection rejects the promise with a `RelayGatewayError` carrying a
 * closed `ApiFailure` envelope whose `code` is always `relay_rejected`.
 * Messages are fixed and never echo relay payload bytes, capabilities,
 * cookies, recovery values, provider secrets, or hashes.
 */

import type { ApiFailure, NextAction } from "../contracts";

/** Closed internal reasons a relay envelope was rejected. */
export const RELAY_REJECTION_REASONS = [
  "malformed_session",
  "malformed_generation",
  "malformed_envelope",
  "relay_gate_open",
  "session_unauthenticated",
  "session_not_found",
  "session_not_active",
  "stale_generation",
  "modality_source_mismatch",
  "source_not_selected",
  "source_not_fresh",
  "source_stale_generation",
  "authority_rejected",
  "provider_open_failed",
  "provider_response_invalid",
  "provider_connection_lost",
  "provider_send_failed",
  "provider_rejected",
] as const;
export type RelayRejectionReason = (typeof RELAY_REJECTION_REASONS)[number];

const SAFE_MESSAGES: Readonly<Record<RelayRejectionReason, string>> = {
  malformed_session: "Relay session identifier is invalid.",
  malformed_generation: "Relay authorization generation is invalid.",
  malformed_envelope: "Relay envelope is malformed.",
  relay_gate_open: "Relay is closed for this session after a terminal provider failure.",
  session_unauthenticated: "Session authentication failed.",
  session_not_found: "Session was not found.",
  session_not_active: "Session lifecycle phase does not accept relay.",
  stale_generation: "Relay authorization generation is stale.",
  modality_source_mismatch: "Envelope modality does not match its source.",
  source_not_selected: "Relay source is not selected for this session.",
  source_not_fresh: "Relay source is not active or fresh.",
  source_stale_generation: "Relay source authority is stale.",
  authority_rejected: "Session authority rejected the relay envelope.",
  provider_open_failed: "Provider session could not be opened.",
  provider_response_invalid: "Provider transport returned an invalid response.",
  provider_connection_lost: "Provider connection was lost.",
  provider_send_failed: "Provider transport failed to send the envelope.",
  provider_rejected: "Provider rejected the relay envelope.",
};

/** Builds one closed `ApiFailure` with `code: "relay_rejected"`. */
export function relayRejectedFailure(
  reason: RelayRejectionReason,
  nextActions: readonly NextAction[] = ["none"],
): ApiFailure {
  return {
    ok: false,
    error: {
      code: "relay_rejected",
      retryable: false,
      nextActions: [...nextActions],
      message: SAFE_MESSAGES[reason],
    },
  };
}

/** Rejected relay operation carrying its closed `relay_rejected` envelope. */
export class RelayGatewayError extends Error {
  readonly failure: ApiFailure;
  readonly reason: RelayRejectionReason;

  constructor(reason: RelayRejectionReason, nextActions?: readonly NextAction[]) {
    const failure = relayRejectedFailure(reason, nextActions);
    super(failure.error.message);
    this.name = "RelayGatewayError";
    this.reason = reason;
    this.failure = failure;
  }

  get code(): "relay_rejected" {
    return "relay_rejected";
  }

  get retryable(): boolean {
    return false;
  }

  get nextActions(): readonly NextAction[] {
    return this.failure.error.nextActions;
  }
}

export function isRelayGatewayError(
  value: unknown,
): value is RelayGatewayError {
  return (
    value instanceof RelayGatewayError &&
    value.failure !== undefined &&
    value.failure.error.code === "relay_rejected"
  );
}
