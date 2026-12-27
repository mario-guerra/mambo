/**
 * Rehearsal v5 — in-memory session repository (MAMBO-57569-03-F1).
 *
 * The repository is the sole active-session authority: sessions live only in
 * this process's `Map`, keyed by opaque sessionId and indexed by cookie hash.
 * Every repository instance carries an opaque process epoch; a cookie minted
 * by another process epoch resolves to `process_loss` and never fabricates
 * continuity.
 */

import { randomBytes } from "node:crypto";

import type {
  CapabilityHash,
  CapabilityRecord,
  CapabilityValue,
  Clock,
  SessionId,
  SessionRecord,
} from "../contracts";
import {
  CapabilityKernel,
  type CapabilityRejectionReason,
  type IssuedCapability,
} from "../capability";
import {
  isWellFormedCookieHash,
  isWellFormedProcessEpoch,
  type ParsedCookie,
} from "./cookies";

/** Absolute session lifetime ceiling: 24 hours. */
export const SESSION_MAX_TTL_MS = 24 * 60 * 60 * 1000;
export const DEFAULT_PROCESS_EPOCH_BYTES = 16;

export interface SessionRepositoryOptions {
  clock: Clock;
  /** Opaque per-process epoch; generated when omitted. */
  processEpoch?: string;
  /** Absolute lifetime ceiling; defaults to and may not exceed 24 hours. */
  maxSessionTtlMs?: number;
  capabilityKernel?: CapabilityKernel;
}

export interface StoreSessionInput {
  record: SessionRecord;
  sessionCookieHash: string;
}

export type SessionResolutionFailureCode =
  | "process_loss"
  | "session_not_found"
  | "session_expired";

export type SessionResolution =
  | { ok: true; record: SessionRecord }
  | { ok: false; code: SessionResolutionFailureCode };

export interface CapabilityConsumptionRequest {
  sessionId: SessionId;
  capability: CapabilityValue;
  /** Optional override for deterministic tests; defaults to the injected clock. */
  serverNow?: Date;
}

export type CapabilityConsumptionResult =
  | { ok: true; successor: IssuedCapability }
  | { ok: false; code: "invalid_capability"; reason: CapabilityRejectionReason };

interface StoredSession {
  record: SessionRecord;
  sessionCookieHash: string;
}

function invalidCapability(
  reason: CapabilityRejectionReason,
): CapabilityConsumptionResult {
  return { ok: false, code: "invalid_capability", reason };
}

export class SessionRepository {
  readonly processEpoch: string;
  readonly maxSessionTtlMs: number;
  readonly capabilityKernel: CapabilityKernel;

  private readonly clock: Clock;
  private readonly sessions = new Map<SessionId, StoredSession>();
  private readonly sessionIdsBySessionCookieHash = new Map<string, SessionId>();
  private readonly sessionIdsByRecoveryCookieHash = new Map<string, SessionId>();
  private readonly capabilities = new Map<CapabilityHash, CapabilityRecord>();

  constructor(options: SessionRepositoryOptions) {
    if (!options || typeof options !== "object") {
      throw new TypeError("SessionRepository options must be an object");
    }
    if (!options.clock || typeof options.clock.nowServer !== "function") {
      throw new TypeError(
        "SessionRepository option `clock` must implement Clock.nowServer()",
      );
    }
    this.clock = options.clock;

    const processEpoch =
      options.processEpoch ??
      randomBytes(DEFAULT_PROCESS_EPOCH_BYTES).toString("base64url");
    if (!isWellFormedProcessEpoch(processEpoch)) {
      throw new TypeError(
        "SessionRepository processEpoch must be an opaque 1-64 character token",
      );
    }
    this.processEpoch = processEpoch;

    const maxSessionTtlMs = options.maxSessionTtlMs ?? SESSION_MAX_TTL_MS;
    if (
      !Number.isSafeInteger(maxSessionTtlMs) ||
      maxSessionTtlMs <= 0 ||
      maxSessionTtlMs > SESSION_MAX_TTL_MS
    ) {
      throw new RangeError(
        "SessionRepository maxSessionTtlMs must be a positive integer no greater than 24 hours",
      );
    }
    this.maxSessionTtlMs = maxSessionTtlMs;
    this.capabilityKernel = options.capabilityKernel ?? new CapabilityKernel();
  }

  get sessionCount(): number {
    return this.sessions.size;
  }

  get capabilityCount(): number {
    return this.capabilities.size;
  }

  /** Stores a new session after enforcing uniqueness and the 24-hour ceiling. */
  createSession(input: StoreSessionInput): SessionRecord {
    if (!input || typeof input !== "object") {
      throw new TypeError("Session create input must be an object");
    }
    const { record, sessionCookieHash } = input;
    if (!record || typeof record !== "object") {
      throw new TypeError("Session record must be an object");
    }
    if (typeof record.sessionId !== "string" || record.sessionId.length === 0) {
      throw new TypeError("Session record sessionId must be a non-empty string");
    }
    if (this.sessions.has(record.sessionId)) {
      throw new Error(`Session ${record.sessionId} already exists`);
    }
    if (
      typeof sessionCookieHash !== "string" ||
      !isWellFormedCookieHash(sessionCookieHash)
    ) {
      throw new TypeError("Session cookie hash must be a SHA-256 hex digest");
    }
    if (!isWellFormedCookieHash(record.recoveryCookieHash)) {
      throw new TypeError("Recovery cookie hash must be a SHA-256 hex digest");
    }
    if (sessionCookieHash === record.recoveryCookieHash) {
      throw new Error(
        "Session and recovery cookie hashes must be distinct",
      );
    }
    if (this.sessionIdsBySessionCookieHash.has(sessionCookieHash)) {
      throw new Error("Session cookie hash is already bound to a session");
    }
    if (this.sessionIdsByRecoveryCookieHash.has(record.recoveryCookieHash)) {
      throw new Error("Recovery cookie hash is already bound to a session");
    }

    const createdAt = Date.parse(record.createdAtServer);
    const expiresAt = Date.parse(record.expiresAtServer);
    if (!Number.isFinite(createdAt) || !Number.isFinite(expiresAt)) {
      throw new RangeError("Session timestamps must be valid ISO timestamps");
    }
    if (expiresAt <= createdAt) {
      throw new RangeError("Session expiry must be after its creation time");
    }
    if (expiresAt - createdAt > this.maxSessionTtlMs) {
      throw new RangeError(
        "Session expiry must not exceed the absolute 24-hour maximum",
      );
    }

    this.sessions.set(record.sessionId, { record, sessionCookieHash });
    this.sessionIdsBySessionCookieHash.set(sessionCookieHash, record.sessionId);
    this.sessionIdsByRecoveryCookieHash.set(
      record.recoveryCookieHash,
      record.sessionId,
    );
    return record;
  }

  /** Returns the live session for `sessionId`, or null when missing/expired. */
  getSession(sessionId: SessionId): SessionRecord | null {
    const stored = this.sessions.get(sessionId);
    if (!stored) {
      return null;
    }
    if (this.isExpired(stored.record, this.clock.nowServer())) {
      return null;
    }
    return stored.record;
  }

  hasSession(sessionId: SessionId): boolean {
    return this.sessions.has(sessionId);
  }

  resolveSession(sessionId: SessionId): SessionResolution {
    const stored = this.sessions.get(sessionId);
    if (!stored) {
      return { ok: false, code: "session_not_found" };
    }
    if (this.isExpired(stored.record, this.clock.nowServer())) {
      return { ok: false, code: "session_expired" };
    }
    return { ok: true, record: stored.record };
  }

  /** Looks up a session by either session or recovery cookie hash. */
  lookupByCookieHash(cookieHash: string): SessionRecord | null {
    if (!isWellFormedCookieHash(cookieHash)) {
      return null;
    }
    const sessionId =
      this.sessionIdsBySessionCookieHash.get(cookieHash) ??
      this.sessionIdsByRecoveryCookieHash.get(cookieHash);
    if (sessionId === undefined) {
      return null;
    }
    return this.getSession(sessionId);
  }

  getSessionBySessionCookieHash(cookieHash: string): SessionRecord | null {
    if (!isWellFormedCookieHash(cookieHash)) {
      return null;
    }
    const sessionId = this.sessionIdsBySessionCookieHash.get(cookieHash);
    return sessionId === undefined ? null : this.getSession(sessionId);
  }

  getSessionByRecoveryCookieHash(cookieHash: string): SessionRecord | null {
    if (!isWellFormedCookieHash(cookieHash)) {
      return null;
    }
    const sessionId = this.sessionIdsByRecoveryCookieHash.get(cookieHash);
    return sessionId === undefined ? null : this.getSession(sessionId);
  }

  /**
   * Resolves a parsed cookie against this process. A cookie from another
   * process epoch yields `process_loss` and never creates or revives a session.
   */
  resolveCookie(parsed: ParsedCookie): SessionResolution {
    if (!parsed || typeof parsed !== "object") {
      return { ok: false, code: "session_not_found" };
    }
    if (parsed.processEpoch !== this.processEpoch) {
      return { ok: false, code: "process_loss" };
    }
    if (!isWellFormedCookieHash(parsed.hash)) {
      return { ok: false, code: "session_not_found" };
    }
    const index =
      parsed.kind === "recovery"
        ? this.sessionIdsByRecoveryCookieHash
        : parsed.kind === "session"
          ? this.sessionIdsBySessionCookieHash
          : null;
    if (index === null) {
      return { ok: false, code: "session_not_found" };
    }
    const sessionId = index.get(parsed.hash);
    if (sessionId === undefined) {
      return { ok: false, code: "session_not_found" };
    }
    return this.resolveSession(sessionId);
  }

  deleteSession(sessionId: SessionId): boolean {
    const stored = this.sessions.get(sessionId);
    if (!stored) {
      return false;
    }
    this.sessions.delete(sessionId);
    this.sessionIdsBySessionCookieHash.delete(stored.sessionCookieHash);
    this.sessionIdsByRecoveryCookieHash.delete(
      stored.record.recoveryCookieHash,
    );
    return true;
  }

  /** Stores a hash-only capability record; duplicates fail closed. */
  storeCapability(record: CapabilityRecord): void {
    if (!record || typeof record !== "object") {
      throw new TypeError("Capability record must be an object");
    }
    if (!this.capabilityKernel.isWellFormedHash(record.capabilityHash)) {
      throw new TypeError("Capability hash must be a SHA-256 hex digest");
    }
    if (typeof record.sessionId !== "string" || record.sessionId.length === 0) {
      throw new TypeError("Capability sessionId must be a non-empty string");
    }
    if (this.capabilities.has(record.capabilityHash)) {
      throw new Error("Capability record already exists");
    }
    this.capabilities.set(record.capabilityHash, record);
  }

  getCapability(capabilityHash: CapabilityHash): CapabilityRecord | null {
    return this.capabilities.get(capabilityHash) ?? null;
  }

  deleteCapability(capabilityHash: CapabilityHash): boolean {
    return this.capabilities.delete(capabilityHash);
  }

  /** Marks a stored capability revoked; revoked capabilities never verify. */
  revokeCapability(capabilityHash: CapabilityHash): boolean {
    const record = this.capabilities.get(capabilityHash);
    if (!record) {
      return false;
    }
    record.revoked = true;
    return true;
  }

  /**
   * Atomically verifies and consumes one capability, then issues exactly one
   * successor in the same session. Every rejected class returns
   * `invalid_capability` with no mutation and no successor.
   */
  consumeCapability(
    request: CapabilityConsumptionRequest,
  ): CapabilityConsumptionResult {
    if (!request || typeof request !== "object") {
      return invalidCapability("malformed");
    }
    const { sessionId, capability } = request;
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      return invalidCapability("malformed");
    }
    if (!this.capabilityKernel.isWellFormedValue(capability)) {
      return invalidCapability("malformed");
    }
    const serverNow = request.serverNow ?? this.clock.nowServer();
    if (
      !(serverNow instanceof Date) ||
      Number.isNaN(serverNow.getTime())
    ) {
      return invalidCapability("malformed");
    }

    const stored = this.sessions.get(sessionId);
    if (!stored) {
      return invalidCapability("cross_session");
    }

    const capabilityHash = this.capabilityKernel.hash(capability);
    const record = this.capabilities.get(capabilityHash) ?? null;
    const verification = this.capabilityKernel.verifySubmission({
      capability,
      sessionId,
      record,
      serverNow,
    });
    if (!verification.ok) {
      return verification;
    }
    if (this.isExpired(stored.record, serverNow)) {
      return invalidCapability("expired");
    }

    const expiresAtServer = new Date(stored.record.expiresAtServer);
    const successor = this.capabilityKernel.issueSuccessor(
      verification.record,
      {
        sessionId,
        issuedAtServer: serverNow,
        expiresAtServer,
      },
    );

    // All checks and successor generation succeeded; apply the mutation
    // synchronously so no partial state is observable between steps.
    verification.record.consumed = true;
    this.capabilities.set(successor.record.capabilityHash, successor.record);
    stored.record.capabilityChainHeadHash = successor.record.capabilityHash;
    stored.record.capabilityChainHeadIssuedAtServer =
      successor.record.issuedAtServer;
    return { ok: true, successor };
  }

  private isExpired(record: SessionRecord, serverNow: Date): boolean {
    const expiresAt = Date.parse(record.expiresAtServer);
    if (!Number.isFinite(expiresAt)) {
      return true;
    }
    return expiresAt <= serverNow.getTime();
  }
}
