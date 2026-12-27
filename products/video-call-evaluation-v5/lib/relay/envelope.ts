/**
 * Rehearsal v5 — relay envelope validation and transient buffer clearing
 * (MAMBO-57569-03-F3).
 *
 * Relay envelopes are transient: validation rejects malformed shapes before
 * any provider transmission, normalization copies only the frozen contract
 * fields, and `clearRelayEnvelopeBuffer` overwrites the transient payload
 * string with an empty value after send or discard so no relay buffer remains
 * referenced. Media bytes are never logged, stored, or persisted.
 */

import type { RelayEnvelope } from "../contracts";
import { MODALITIES, SOURCE_KINDS } from "../contracts";

const MODALITY_SET: ReadonlySet<string> = new Set<string>(MODALITIES);
const SOURCE_KIND_SET: ReadonlySet<string> = new Set<string>(SOURCE_KINDS);

export function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isSafeNonNegativeInteger(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value >= 0
  );
}

/** True only for the exact frozen `RelayEnvelope` shape. */
export function isWellFormedRelayEnvelope(
  value: unknown,
): value is RelayEnvelope {
  if (!isPlainRecord(value)) {
    return false;
  }
  if (typeof value.kind !== "string" || !MODALITY_SET.has(value.kind)) {
    return false;
  }
  if (
    typeof value.sourceKind !== "string" ||
    !SOURCE_KIND_SET.has(value.sourceKind)
  ) {
    return false;
  }
  if (!isSafeNonNegativeInteger(value.authorizationGeneration)) {
    return false;
  }
  if (!isSafeNonNegativeInteger(value.sequence)) {
    return false;
  }
  if (!isPlainRecord(value.payload)) {
    return false;
  }
  if (
    !isNonEmptyString(value.payload.mimeType) ||
    typeof value.payload.data !== "string"
  ) {
    return false;
  }
  return true;
}

/** Copies only the frozen contract fields into a fresh transient envelope. */
export function normalizeRelayEnvelope(envelope: RelayEnvelope): RelayEnvelope {
  return {
    kind: envelope.kind,
    sourceKind: envelope.sourceKind,
    authorizationGeneration: envelope.authorizationGeneration,
    sequence: envelope.sequence,
    payload: {
      mimeType: envelope.payload.mimeType,
      data: envelope.payload.data,
    },
  };
}

/**
 * Clears the transient relay buffer after send or discard. Frozen caller
 * objects that cannot be mutated are left untouched; the gateway and adapter
 * always clear their own transient copies.
 */
export function clearRelayEnvelopeBuffer(envelope: unknown): void {
  if (!isPlainRecord(envelope)) {
    return;
  }
  const payload = envelope.payload;
  if (!isPlainRecord(payload)) {
    return;
  }
  try {
    payload.data = "";
  } catch {
    // A frozen envelope cannot be mutated; internal transient copies are still cleared.
  }
}
