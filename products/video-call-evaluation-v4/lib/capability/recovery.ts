/**
 * Recovery authority — component C5 recovery half (MAMBO-4752-06-RECOVERY).
 *
 * Read-only, non-consuming recovery authority for one session:
 * - `issueCookie` mints one opaque 256-bit-class recovery token, returns the
 *   raw value exactly once together with its `Set-Cookie` attributes
 *   (`Secure; HttpOnly; SameSite=Strict; Path=/api/sessions/{encodedId};
 *   Max-Age` bounded by the remaining session lifetime), and stores only the
 *   SHA-256 hex digest of the value;
 * - `recover` applies the injected per-session rate limiter before cookie
 *   verification, rejects missing, malformed, wrong-session, revoked, or
 *   expired cookies as `RECOVERY_AUTH_INVALID`, then reads the authoritative
 *   phase from the injected authority reader and the current usable head from
 *   the capability chain's read-only snapshot. It never consumes, rotates,
 *   mutates, or reissues chain authority;
 * - `revokeCookie` revokes the session's recovery authority idempotently.
 *
 * Failure precedence is deterministic: malformed session id -> rate limit
 * (`RECOVERY_RATE_LIMITED`) -> cookie verification
 * (`RECOVERY_AUTH_INVALID`) -> authority lookup -> chain snapshot. Recovery
 * views preserve the truthful authoritative phase; non-recoverable authority,
 * an absent or expired head, and terminal (`unsettled`, `expired`, `lost`)
 * phases always expose `headCapability: null`.
 *
 * Committed repository integration provenance (read from the live tree at
 * implementation time; no other product file was modified):
 * - products/video-call-evaluation-v4/lib/capability/chain.ts exposes the
 *   read-only, lock-serialized `readHeadForRecovery(sessionId)` snapshot used
 *   here; chain head/epoch state is consumed only through that snapshot.
 * - products/video-call-evaluation-v4/lib/contracts/index.ts already defines
 *   `Phase`, the `RECOVERY_AUTH_INVALID` / `RECOVERY_RATE_LIMITED` /
 *   `SESSION_NOT_FOUND` / `SESSION_EXPIRED` / `CAPABILITY_REVOKED` /
 *   `MALFORMED_INPUT` error codes.
 * - products/video-call-evaluation-v4/lib/session/lifecycle.ts exports the
 *   strict ISO-8601 parser `parseSessionInstantMs`.
 * - products/video-call-evaluation-v4/vitest.config.ts already collects
 *   `lib/**\/*.test.ts`, so `lib/capability/chain.test.ts` runs unchanged.
 * - .lockedfiles protects none of the files created or extended here:
 *   `lib/capability/recovery.ts` and `lib/capability/chain.test.ts`.
 */

import { createHash, randomBytes, timingSafeEqual } from "node:crypto";

import type { ErrorCode, Phase } from "../contracts";
import { parseSessionInstantMs } from "../session/lifecycle";
import type { CapabilityChain, RecoveryHeadResult } from "./chain";

/** Recovery cookie name used in the `Set-Cookie` header. */
export const RECOVERY_COOKIE_NAME = "recovery";

/** Length of an unpadded 256-bit base64url recovery cookie token. */
export const RECOVERY_COOKIE_TOKEN_LENGTH = 43;

const RECOVERY_COOKIE_TOKEN_PATTERN = /^[A-Za-z0-9_-]{43}$/;
const MAX_TOKEN_GENERATION_ATTEMPTS = 8;

const VALID_PHASES: ReadonlySet<string> = new Set<Phase>([
  "admitted",
  "active",
  "ending",
  "settling",
  "settled",
  "released",
  "unsettled",
  "evaluating",
  "evaluation_failed",
  "report_ready",
  "expired",
  "lost",
]);

/** Phases that must never expose a usable head capability. */
const NO_HEAD_PHASES: ReadonlySet<Phase> = new Set<Phase>([
  "unsettled",
  "expired",
  "lost",
]);

/** Typed recovery failure codes from the shared spec error taxonomy. */
export type RecoveryErrorCode = Extract<
  ErrorCode,
  | "RECOVERY_AUTH_INVALID"
  | "RECOVERY_RATE_LIMITED"
  | "SESSION_NOT_FOUND"
  | "SESSION_EXPIRED"
  | "CAPABILITY_REVOKED"
  | "MALFORMED_INPUT"
>;

/** Injected deterministic server clock returning a strict ISO-8601 instant. */
export type Clock = {
  readonly now: () => string;
};

/** Authoritative session view supplied by the injected authority reader. */
export type AuthorityView = {
  readonly phase: Phase;
  /** False once the session authority no longer grants a usable head. */
  readonly recoverable: boolean;
};

/**
 * Injected reader returning the authoritative phase and recoverable status.
 * `null` means the session authority does not exist.
 */
export type AuthorityReader = (
  sessionId: string,
) => AuthorityView | null | Promise<AuthorityView | null>;

/**
 * Injected per-session recovery attempt rate limiter. `admit` returns true
 * when the attempt may proceed and false when it is denied.
 */
export type RateLimiter = {
  readonly admit: (sessionId: string) => boolean | Promise<boolean>;
};

/** Read-only recovery view returned by {@link RecoveryAuthority.recover}. */
export type RecoveryView = {
  readonly phase: Phase;
  readonly headCapability: string | null;
  readonly chainEpoch: number;
  /** Head expiry instant (the session expiry carried by the chain head). */
  readonly expiresAt: string;
  /** Server timestamp of this recovery read. */
  readonly recoveredAt: string;
};

/** Read-only chain head snapshot consumed from the capability chain. */
export type RecoveryHeadSnapshot = {
  readonly headCapability: string | null;
  readonly chainEpoch: number;
  readonly expiresAt: string;
};

/** Inputs to the pure {@link RecoveryAuthority.recoveryView} projection. */
export type RecoveryViewInput = {
  readonly authority: AuthorityView;
  readonly head: RecoveryHeadSnapshot | null;
  readonly sessionExpiresAt: string;
  readonly recoveredAt: string;
};

/** `Set-Cookie` attributes returned once at recovery cookie issuance. */
export type RecoveryCookieAttributes = {
  readonly secure: true;
  readonly httpOnly: true;
  readonly sameSite: "Strict";
  readonly path: string;
  readonly maxAgeSeconds: number;
};

export type IssuedRecoveryCookie = {
  readonly name: string;
  /** Raw recovery cookie value; returned exactly once and never stored. */
  readonly value: string;
  readonly attributes: RecoveryCookieAttributes;
  readonly expiresAt: string;
  /** Complete `Set-Cookie` header value. */
  readonly setCookie: string;
};

export type IssueCookieResult =
  | ({ readonly ok: true; readonly sessionId: string } & IssuedRecoveryCookie)
  | { readonly ok: false; readonly error: RecoveryErrorCode };

export type RecoverResult =
  | ({ readonly ok: true } & RecoveryView)
  | { readonly ok: false; readonly error: RecoveryErrorCode };

export type RevokeCookieResult =
  | { readonly ok: true; readonly sessionId: string }
  | { readonly ok: false; readonly error: RecoveryErrorCode };

export type RecoveryAuthorityOptions = {
  /** Capability chain exposing the read-only recovery head snapshot. */
  readonly chain: Pick<CapabilityChain, "readHeadForRecovery">;
  readonly authorityReader: AuthorityReader;
  readonly rateLimiter: RateLimiter;
  readonly clock: Clock;
  /** Injected opaque cookie token generator; defaults to 32 random bytes. */
  readonly generateCookieValue?: () => string;
};

type RecoveryCookieRecord = {
  tokenHash: string;
  expiresAtMs: number;
  expiresAt: string;
  revoked: boolean;
};

type UnknownRecord = Record<string, unknown>;

function isUnknownRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function hashesEqual(left: string, right: string): boolean {
  const leftBytes = Buffer.from(left, "utf8");
  const rightBytes = Buffer.from(right, "utf8");
  return (
    leftBytes.length === rightBytes.length &&
    timingSafeEqual(leftBytes, rightBytes)
  );
}

function defaultGenerateCookieValue(): string {
  return randomBytes(32).toString("base64url");
}

function parseAuthorityView(value: unknown): AuthorityView | null {
  if (!isUnknownRecord(value)) return null;
  const { phase, recoverable } = value;
  if (typeof phase !== "string" || !VALID_PHASES.has(phase)) return null;
  if (typeof recoverable !== "boolean") return null;
  return { phase: phase as Phase, recoverable };
}

/**
 * In-memory recovery authority for one process. Only SHA-256 hashes of issued
 * cookie values are retained; raw values are returned once at issuance and
 * never logged, persisted, or serialized into recovery results.
 */
export class RecoveryAuthority {
  private readonly sessions = new Map<string, RecoveryCookieRecord>();
  private readonly chain: Pick<CapabilityChain, "readHeadForRecovery">;
  private readonly authorityReader: AuthorityReader;
  private readonly rateLimiter: RateLimiter;
  private readonly clock: Clock;
  private readonly generateCookieValue: () => string;

  constructor(options: RecoveryAuthorityOptions) {
    const settings: unknown = options;
    if (!isUnknownRecord(settings)) {
      throw new TypeError("RecoveryAuthority options must be an object");
    }

    const chain = settings.chain;
    if (
      !isUnknownRecord(chain) ||
      typeof chain.readHeadForRecovery !== "function"
    ) {
      throw new TypeError(
        "RecoveryAuthority option `chain` must expose readHeadForRecovery",
      );
    }
    if (typeof settings.authorityReader !== "function") {
      throw new TypeError(
        "RecoveryAuthority option `authorityReader` must be a function",
      );
    }
    const rateLimiter = settings.rateLimiter;
    if (!isUnknownRecord(rateLimiter) || typeof rateLimiter.admit !== "function") {
      throw new TypeError(
        "RecoveryAuthority option `rateLimiter` must expose admit",
      );
    }
    const clock = settings.clock;
    if (!isUnknownRecord(clock) || typeof clock.now !== "function") {
      throw new TypeError("RecoveryAuthority option `clock` must expose now");
    }
    const generateCookieValue =
      settings.generateCookieValue ?? defaultGenerateCookieValue;
    if (typeof generateCookieValue !== "function") {
      throw new TypeError(
        "RecoveryAuthority option `generateCookieValue` must be a function",
      );
    }

    this.chain = chain as Pick<CapabilityChain, "readHeadForRecovery">;
    this.authorityReader = settings.authorityReader as AuthorityReader;
    this.rateLimiter = rateLimiter as RateLimiter;
    this.clock = clock as Clock;
    this.generateCookieValue = generateCookieValue as () => string;
  }

  /**
   * Issue a recovery cookie value exactly once and return its `Set-Cookie`
   * attributes. Only the SHA-256 hash is stored; a new issuance replaces (and
   * therefore invalidates) the session's previous recovery cookie.
   */
  async issueCookie(sessionId: string): Promise<IssueCookieResult> {
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    let path: string;
    try {
      path = `/api/sessions/${encodeURIComponent(sessionId)}`;
    } catch {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const now = this.readNow();
    if (now === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    let headResult: RecoveryHeadResult;
    try {
      headResult = await this.chain.readHeadForRecovery(sessionId);
    } catch {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    if (!headResult.ok) {
      return {
        ok: false,
        error:
          headResult.error === "SESSION_NOT_FOUND"
            ? "SESSION_NOT_FOUND"
            : "MALFORMED_INPUT",
      };
    }

    const sessionExpiresAtMs = parseSessionInstantMs(headResult.expiresAt);
    if (sessionExpiresAtMs === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    if (now.ms >= sessionExpiresAtMs) {
      return { ok: false, error: "SESSION_EXPIRED" };
    }
    if (headResult.headCapability === null) {
      return { ok: false, error: "CAPABILITY_REVOKED" };
    }

    const remainingMs = sessionExpiresAtMs - now.ms;
    const maxAgeSeconds = Math.floor(remainingMs / 1000);
    const cookieExpiresAtMs = now.ms + maxAgeSeconds * 1000;
    const expiresAt = new Date(cookieExpiresAtMs).toISOString();

    const generated = this.generateUniqueCookieValue();
    if (generated === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    this.sessions.set(sessionId, {
      tokenHash: generated.hash,
      expiresAtMs: cookieExpiresAtMs,
      expiresAt,
      revoked: false,
    });

    const attributes: RecoveryCookieAttributes = {
      secure: true,
      httpOnly: true,
      sameSite: "Strict",
      path,
      maxAgeSeconds,
    };
    const setCookie =
      `${RECOVERY_COOKIE_NAME}=${generated.value}; Secure; HttpOnly; ` +
      `SameSite=Strict; Path=${path}; Max-Age=${maxAgeSeconds}`;

    return {
      ok: true,
      sessionId,
      name: RECOVERY_COOKIE_NAME,
      value: generated.value,
      attributes,
      expiresAt,
      setCookie,
    };
  }

  /**
   * Read-only session-bound recovery-cookie verification shared by the
   * read-only recovery and snapshot routes. Never consumes, rotates, mutates,
   * or issues recovery authority and performs no rate limiting (callers own
   * their route-local limiter). Missing, malformed, wrong-session, revoked,
   * or expired cookies all fail closed as `false`.
   */
  verifyRecoveryCookie(sessionId: string, cookieValue: unknown): boolean {
    if (!isNonEmptyString(sessionId)) return false;
    const now = this.readNow();
    if (now === null) return false;
    return this.readVerifiedCookie(sessionId, cookieValue, now.ms) !== null;
  }

  /**
   * Verify recovery authority and return the read-only recovery view.
   * Rate limiting runs before cookie verification; a denied attempt returns
   * `RECOVERY_RATE_LIMITED` without reading or mutating chain state.
   */
  async recover(sessionId: string, cookieValue: unknown): Promise<RecoverResult> {
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    let admitted: unknown;
    try {
      admitted = await this.rateLimiter.admit(sessionId);
    } catch {
      admitted = false;
    }
    if (admitted !== true) {
      return { ok: false, error: "RECOVERY_RATE_LIMITED" };
    }

    const now = this.readNow();
    if (now === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const record = this.readVerifiedCookie(sessionId, cookieValue, now.ms);
    if (record === null) {
      return { ok: false, error: "RECOVERY_AUTH_INVALID" };
    }

    let authorityValue: unknown;
    try {
      authorityValue = await this.authorityReader(sessionId);
    } catch {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    if (authorityValue === null) {
      return { ok: false, error: "SESSION_NOT_FOUND" };
    }
    const authority = parseAuthorityView(authorityValue);
    if (authority === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    let head: RecoveryHeadSnapshot | null;
    try {
      const headResult = await this.chain.readHeadForRecovery(sessionId);
      if (!headResult.ok) {
        if (headResult.error === "SESSION_NOT_FOUND") {
          head = null;
        } else {
          return { ok: false, error: "MALFORMED_INPUT" };
        }
      } else {
        head = {
          headCapability: headResult.headCapability,
          chainEpoch: headResult.chainEpoch,
          expiresAt: headResult.expiresAt,
        };
      }
    } catch {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const view = this.recoveryView({
      authority,
      head,
      sessionExpiresAt: record.expiresAt,
      recoveredAt: now.value,
    });
    return { ok: true, ...view };
  }

  /**
   * Revoke recovery authority for the session. Idempotent: revoking a session
   * without an active cookie is a no-op success.
   */
  revokeCookie(sessionId: string): RevokeCookieResult {
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    const record = this.sessions.get(sessionId);
    if (record !== undefined) {
      record.revoked = true;
    }
    return { ok: true, sessionId };
  }

  /**
   * Pure projection of authoritative facts into a recovery view. Terminal
   * phases and non-recoverable authority never expose a head capability; an
   * absent or expired head also yields `headCapability: null` while preserving
   * the authoritative phase.
   */
  recoveryView(input: RecoveryViewInput): RecoveryView {
    const { authority, head, sessionExpiresAt, recoveredAt } = input;
    const phase = authority.phase;
    const recoveredAtMs = parseSessionInstantMs(recoveredAt);

    let chainEpoch = 0;
    let expiresAt = sessionExpiresAt;
    let headCapability: string | null = null;

    if (head !== null) {
      chainEpoch = head.chainEpoch;
      expiresAt = head.expiresAt;
      if (head.headCapability !== null) {
        const headExpiresAtMs = parseSessionInstantMs(head.expiresAt);
        const usable =
          authority.recoverable &&
          !NO_HEAD_PHASES.has(phase) &&
          recoveredAtMs !== null &&
          headExpiresAtMs !== null &&
          recoveredAtMs < headExpiresAtMs;
        if (usable) {
          headCapability = head.headCapability;
        }
      }
    }

    return { phase, headCapability, chainEpoch, expiresAt, recoveredAt };
  }

  private readVerifiedCookie(
    sessionId: string,
    cookieValue: unknown,
    nowMs: number,
  ): RecoveryCookieRecord | null {
    if (
      typeof cookieValue !== "string" ||
      !RECOVERY_COOKIE_TOKEN_PATTERN.test(cookieValue)
    ) {
      return null;
    }
    const record = this.sessions.get(sessionId);
    if (record === undefined) return null;
    if (record.revoked) return null;
    if (nowMs >= record.expiresAtMs) return null;
    const presentedHash = sha256Hex(cookieValue);
    if (!hashesEqual(presentedHash, record.tokenHash)) return null;
    return record;
  }

  private readNow(): { value: string; ms: number } | null {
    let value: unknown;
    try {
      value = this.clock.now();
    } catch {
      return null;
    }
    if (typeof value !== "string") return null;
    const ms = parseSessionInstantMs(value);
    if (ms === null) return null;
    return { value, ms };
  }

  private generateUniqueCookieValue(): { value: string; hash: string } | null {
    for (let attempt = 0; attempt < MAX_TOKEN_GENERATION_ATTEMPTS; attempt += 1) {
      let candidate: unknown;
      try {
        candidate = this.generateCookieValue();
      } catch {
        return null;
      }
      if (
        typeof candidate !== "string" ||
        !RECOVERY_COOKIE_TOKEN_PATTERN.test(candidate)
      ) {
        continue;
      }
      const hash = sha256Hex(candidate);
      let duplicate = false;
      for (const existing of this.sessions.values()) {
        if (hashesEqual(hash, existing.tokenHash)) {
          duplicate = true;
          break;
        }
      }
      if (duplicate) continue;
      return { value: candidate, hash };
    }
    return null;
  }
}
