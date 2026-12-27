/**
 * Rehearsal v5 — active transition gate (MAMBO-57569-03-F2).
 *
 * A session is created in `created` phase and becomes `active` only through an
 * authorized microphone relay envelope under the current authorization
 * generation, the current source selection, and a current supported readiness
 * decision. Visual-only input never activates a session, and a rejected
 * envelope never mutates lifecycle state, relay counts, or capability chain.
 */

import { MODALITIES, SOURCE_KINDS } from "../contracts";
import type {
  AuthorizationGeneration,
  Phase,
  RelayEnvelope,
  SourceSelections,
} from "../contracts";

/** Closed reasons a relay envelope is not authorized for the session. */
export const RELAY_ENVELOPE_REJECTION_REASONS = [
  "malformed_envelope",
  "session_not_active",
  "stale_generation",
  "modality_source_mismatch",
  "source_not_selected",
  "activation_requires_microphone",
  "readiness_not_current",
] as const;
export type RelayEnvelopeRejectionReason =
  (typeof RELAY_ENVELOPE_REJECTION_REASONS)[number];

export interface RelayEnvelopeGateInput {
  readonly phase: Phase;
  readonly sourceSelections: SourceSelections;
  /** Session's current authorization generation. */
  readonly authorizationGeneration: AuthorizationGeneration;
  /** Generation presented by the relay caller. */
  readonly submittedGeneration: AuthorizationGeneration;
  readonly envelope: RelayEnvelope;
  /** True only when readiness is current for the session duration at server time. */
  readonly readinessCurrent: boolean;
}

export type RelayEnvelopeGateResult =
  | { readonly accepted: true; readonly activates: boolean }
  | { readonly accepted: false; readonly reason: RelayEnvelopeRejectionReason };

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isWellFormedEnvelope(envelope: unknown): envelope is RelayEnvelope {
  if (!isPlainRecord(envelope)) {
    return false;
  }
  if (
    typeof envelope.kind !== "string" ||
    !(MODALITIES as readonly string[]).includes(envelope.kind)
  ) {
    return false;
  }
  if (
    typeof envelope.sourceKind !== "string" ||
    !(SOURCE_KINDS as readonly string[]).includes(envelope.sourceKind)
  ) {
    return false;
  }
  if (
    typeof envelope.authorizationGeneration !== "number" ||
    !Number.isSafeInteger(envelope.authorizationGeneration) ||
    envelope.authorizationGeneration < 0
  ) {
    return false;
  }
  if (
    typeof envelope.sequence !== "number" ||
    !Number.isSafeInteger(envelope.sequence) ||
    envelope.sequence < 0
  ) {
    return false;
  }
  if (!isPlainRecord(envelope.payload)) {
    return false;
  }
  if (
    typeof envelope.payload.mimeType !== "string" ||
    envelope.payload.mimeType.length === 0
  ) {
    return false;
  }
  if (typeof envelope.payload.data !== "string") {
    return false;
  }
  return true;
}

/**
 * Pure gate for one relay envelope. Envelopes are accepted only for a session
 * in `created` or `active` phase, under the current generation, from a source
 * that is authorized for the envelope modality and currently selected. In
 * `created` phase only an authorized microphone envelope with current readiness
 * activates the session; a camera or screen envelope cannot.
 */
export function evaluateRelayEnvelope(
  input: RelayEnvelopeGateInput,
): RelayEnvelopeGateResult {
  if (typeof input !== "object" || input === null) {
    throw new TypeError("Relay envelope gate input must be an object");
  }
  const { phase, sourceSelections, envelope } = input;
  if (!isWellFormedEnvelope(envelope)) {
    return { accepted: false, reason: "malformed_envelope" };
  }
  if (phase !== "created" && phase !== "active") {
    return { accepted: false, reason: "session_not_active" };
  }
  if (
    !Number.isSafeInteger(input.authorizationGeneration) ||
    !Number.isSafeInteger(input.submittedGeneration) ||
    input.submittedGeneration !== input.authorizationGeneration ||
    envelope.authorizationGeneration !== input.submittedGeneration
  ) {
    return { accepted: false, reason: "stale_generation" };
  }
  const sourceMatchesModality =
    (envelope.kind === "audio" && envelope.sourceKind === "microphone") ||
    (envelope.kind === "visual" &&
      (envelope.sourceKind === "camera" || envelope.sourceKind === "screen"));
  if (!sourceMatchesModality) {
    return { accepted: false, reason: "modality_source_mismatch" };
  }
  if (!isPlainRecord(sourceSelections) || sourceSelections[envelope.sourceKind] !== true) {
    return { accepted: false, reason: "source_not_selected" };
  }
  if (phase === "created") {
    if (envelope.kind !== "audio" || envelope.sourceKind !== "microphone") {
      return { accepted: false, reason: "activation_requires_microphone" };
    }
    if (input.readinessCurrent !== true) {
      return { accepted: false, reason: "readiness_not_current" };
    }
    return { accepted: true, activates: true };
  }
  return { accepted: true, activates: false };
}
