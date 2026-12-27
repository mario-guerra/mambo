/**
 * Rehearsal v5 — capability kernel (MAMBO-57569-03-F1).
 *
 * Capabilities are 256-bit opaque random values returned once to the
 * authenticated browser response and never persisted in plaintext. The server
 * stores only each capability's SHA-256 hash. Verification compares digests in
 * constant time and rejects malformed lengths before any comparison runs.
 */

import { createHash, randomBytes, timingSafeEqual } from "node:crypto";

import { CAPABILITY_ENTROPY_BITS } from "../contracts";
import type {
  CapabilityHash,
  CapabilityRecord,
  CapabilityValue,
  SessionId,
} from "../contracts";

/** 256 bits = 32 bytes; base64url encodes 32 bytes in 43 characters. */
export const CAPABILITY_VALUE_BYTES = CAPABILITY_ENTROPY_BITS / 8;
export const CAPABILITY_VALUE_LENGTH = Math.ceil(
  (CAPABILITY_VALUE_BYTES * 4) / 3,
);
export const CAPABILITY_HASH_BYTES = 32;
export const CAPABILITY_HASH_HEX_LENGTH = CAPABILITY_HASH_BYTES * 2;

/** Capability expiry is bounded by the session's absolute 24-hour maximum. */
export const CAPABILITY_MAX_TTL_MS = 24 * 60 * 60 * 1000;

const CAPABILITY_VALUE_PATTERN = new RegExp(
  `^[A-Za-z0-9_-]{${CAPABILITY_VALUE_LENGTH}}$`,
);
const CAPABILITY_HASH_PATTERN = /^[0-9a-f]{64}$/;

export type CapabilityRejectionReason =
  | "malformed"
  | "unknown"
  | "expired"
  | "revoked"
  | "cross_session"
  | "duplicate";

export interface CapabilityIssueContext {
  sessionId: SessionId;
  issuedAtServer: Date;
  expiresAtServer: Date;
}

export interface IssuedCapability {
  /** Plaintext capability returned once to the browser response. */
  capability: CapabilityValue;
  /** Hash-only server record; never carries the plaintext capability. */
  record: CapabilityRecord;
}

export interface CapabilitySubmissionInput {
  capability: CapabilityValue;
  sessionId: SessionId;
  record: CapabilityRecord | null;
  serverNow: Date;
}

export type CapabilitySubmissionResult =
  | { ok: true; record: CapabilityRecord }
  | { ok: false; code: "invalid_capability"; reason: CapabilityRejectionReason };

function invalid(
  reason: CapabilityRejectionReason,
): CapabilitySubmissionResult {
  return { ok: false, code: "invalid_capability", reason };
}

function assertValidDate(value: Date, label: string): void {
  if (!(value instanceof Date) || Number.isNaN(value.getTime())) {
    throw new TypeError(`${label} must be a valid Date`);
  }
}

export class CapabilityKernel {
  /** Generates one 256-bit opaque capability value using `node:crypto`. */
  generateValue(): CapabilityValue {
    return randomBytes(CAPABILITY_VALUE_BYTES).toString("base64url");
  }

  /** True only for a canonical 256-bit base64url capability value. */
  isWellFormedValue(value: unknown): value is CapabilityValue {
    if (typeof value !== "string" || value.length !== CAPABILITY_VALUE_LENGTH) {
      return false;
    }
    if (!CAPABILITY_VALUE_PATTERN.test(value)) {
      return false;
    }
    const decoded = Buffer.from(value, "base64url");
    return (
      decoded.length === CAPABILITY_VALUE_BYTES &&
      decoded.toString("base64url") === value
    );
  }

  /** True only for a lowercase hex SHA-256 digest. */
  isWellFormedHash(hash: unknown): hash is CapabilityHash {
    return typeof hash === "string" && CAPABILITY_HASH_PATTERN.test(hash);
  }

  /** Hashes a well-formed capability value with SHA-256 (server-side form). */
  hash(value: CapabilityValue): CapabilityHash {
    if (!this.isWellFormedValue(value)) {
      throw new TypeError(
        "Capability value must be a canonical 256-bit base64url string",
      );
    }
    return createHash("sha256").update(value, "utf8").digest("hex");
  }

  /**
   * Constant-time verification of a presented capability against a stored
   * hash. Malformed values and malformed hashes are rejected before any
   * comparison so unequal lengths never reach `timingSafeEqual`.
   */
  verify(presented: CapabilityValue, expectedHash: CapabilityHash): boolean {
    if (
      !this.isWellFormedValue(presented) ||
      !this.isWellFormedHash(expectedHash)
    ) {
      return false;
    }
    const computed = createHash("sha256").update(presented, "utf8").digest();
    const expected = Buffer.from(expectedHash, "hex");
    if (
      computed.length !== CAPABILITY_HASH_BYTES ||
      expected.length !== CAPABILITY_HASH_BYTES
    ) {
      return false;
    }
    return timingSafeEqual(computed, expected);
  }

  /** Issues a fresh initial capability bound to one session. */
  issue(context: CapabilityIssueContext): IssuedCapability {
    this.assertIssueContext(context);
    const capability = this.generateValue();
    const capabilityHash = this.hash(capability);
    return {
      capability,
      record: {
        capabilityHash,
        sessionId: context.sessionId,
        issuedAtServer: context.issuedAtServer.toISOString(),
        expiresAtServer: context.expiresAtServer.toISOString(),
        consumed: false,
        revoked: false,
      },
    };
  }

  /**
   * Issues exactly one successor for an unconsumed, unrevoked capability in
   * the same session. The caller marks the previous record consumed inside the
   * same atomic mutation; this helper refuses to issue a successor otherwise.
   */
  issueSuccessor(
    previous: CapabilityRecord,
    context: CapabilityIssueContext,
  ): IssuedCapability {
    this.assertIssueContext(context);
    if (!previous || typeof previous !== "object") {
      throw new TypeError("Previous capability record must be an object");
    }
    if (!this.isWellFormedHash(previous.capabilityHash)) {
      throw new TypeError("Previous capability hash is malformed");
    }
    if (previous.sessionId !== context.sessionId) {
      throw new Error(
        "A successor capability must stay bound to the same session",
      );
    }
    if (previous.consumed) {
      throw new Error("A consumed capability cannot issue a successor");
    }
    if (previous.revoked) {
      throw new Error("A revoked capability cannot issue a successor");
    }
    return this.issue(context);
  }

  /**
   * Fail-closed capability submission check. Every rejected class returns
   * `invalid_capability` without mutating the supplied record.
   */
  verifySubmission(input: CapabilitySubmissionInput): CapabilitySubmissionResult {
    if (!input || typeof input !== "object") {
      return invalid("malformed");
    }
    const { capability, sessionId, record, serverNow } = input;
    if (!this.isWellFormedValue(capability)) {
      return invalid("malformed");
    }
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      return invalid("malformed");
    }
    if (!(serverNow instanceof Date) || Number.isNaN(serverNow.getTime())) {
      return invalid("malformed");
    }
    if (record === null) {
      return invalid("unknown");
    }
    if (!record || typeof record !== "object") {
      return invalid("malformed");
    }
    if (!this.isWellFormedHash(record.capabilityHash)) {
      return invalid("malformed");
    }
    if (typeof record.sessionId !== "string" || record.sessionId.length === 0) {
      return invalid("malformed");
    }
    if (
      typeof record.issuedAtServer !== "string" ||
      typeof record.expiresAtServer !== "string"
    ) {
      return invalid("malformed");
    }
    if (
      typeof record.consumed !== "boolean" ||
      typeof record.revoked !== "boolean"
    ) {
      return invalid("malformed");
    }
    const issuedAt = Date.parse(record.issuedAtServer);
    const expiresAt = Date.parse(record.expiresAtServer);
    if (
      !Number.isFinite(issuedAt) ||
      !Number.isFinite(expiresAt) ||
      expiresAt <= issuedAt
    ) {
      return invalid("malformed");
    }
    if (record.sessionId !== sessionId) {
      return invalid("cross_session");
    }
    if (record.revoked) {
      return invalid("revoked");
    }
    if (record.consumed) {
      return invalid("duplicate");
    }
    if (expiresAt <= serverNow.getTime()) {
      return invalid("expired");
    }
    if (!this.verify(capability, record.capabilityHash)) {
      return invalid("malformed");
    }
    return { ok: true, record };
  }

  private assertIssueContext(context: CapabilityIssueContext): void {
    if (!context || typeof context !== "object") {
      throw new TypeError("Capability issue context must be an object");
    }
    if (
      typeof context.sessionId !== "string" ||
      context.sessionId.length === 0
    ) {
      throw new TypeError("Capability sessionId must be a non-empty string");
    }
    assertValidDate(context.issuedAtServer, "issuedAtServer");
    assertValidDate(context.expiresAtServer, "expiresAtServer");
    const ttlMs =
      context.expiresAtServer.getTime() - context.issuedAtServer.getTime();
    if (ttlMs <= 0) {
      throw new RangeError(
        "Capability expiry must be after its issue time",
      );
    }
    if (ttlMs > CAPABILITY_MAX_TTL_MS) {
      throw new RangeError(
        "Capability expiry must not exceed the 24-hour absolute maximum",
      );
    }
  }
}
