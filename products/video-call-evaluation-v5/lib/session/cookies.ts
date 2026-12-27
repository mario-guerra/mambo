/**
 * Rehearsal v5 — session and recovery cookie authority (MAMBO-57569-03-F1).
 *
 * Cookie values carry an opaque process epoch plus an independent 256-bit
 * random secret. The server stores only the SHA-256 hash of each cookie value;
 * the plaintext exists only in the Set-Cookie response and the browser.
 */

import { createHash, randomBytes } from "node:crypto";

export const SESSION_COOKIE_NAME = "rehearsal_session";
export const RECOVERY_COOKIE_NAME = "rehearsal_recovery";
export const SESSION_COOKIE_PATH = "/api/sessions";

export const COOKIE_VALUE_VERSION = "v1";
export const COOKIE_SECRET_BYTES = 32;
export const COOKIE_SECRET_LENGTH = Math.ceil((COOKIE_SECRET_BYTES * 4) / 3);
export const PROCESS_EPOCH_BYTES = 16;
export const COOKIE_HASH_HEX_LENGTH = 64;

const COOKIE_SECRET_PATTERN = new RegExp(
  `^[A-Za-z0-9_-]{${COOKIE_SECRET_LENGTH}}$`,
);
const PROCESS_EPOCH_PATTERN = /^[A-Za-z0-9_-]{1,64}$/;
const COOKIE_HASH_PATTERN = /^[0-9a-f]{64}$/;

export type CookieKind = "session" | "recovery";

export interface MintedCookie {
  kind: CookieKind;
  name: string;
  /** Plaintext cookie value; sent only in the HTTP Set-Cookie response. */
  value: string;
  /** SHA-256 hash of `value`; the only form the server may store. */
  hash: string;
  /** Floor of the remaining lifetime, bounded by the absolute expiry. */
  maxAgeSeconds: number;
  setCookieHeader: string;
}

export interface ParsedCookie {
  kind: CookieKind;
  name: string;
  value: string;
  hash: string;
  processEpoch: string;
  secret: string;
}

export interface CookieAuthorityOptions {
  processEpoch: string;
}

export interface ParsedCookieHeader {
  session: ParsedCookie | null;
  recovery: ParsedCookie | null;
}

export function isWellFormedProcessEpoch(value: unknown): value is string {
  return typeof value === "string" && PROCESS_EPOCH_PATTERN.test(value);
}

export function isWellFormedCookieHash(value: unknown): value is string {
  return typeof value === "string" && COOKIE_HASH_PATTERN.test(value);
}

function cookieName(kind: CookieKind): string {
  return kind === "recovery" ? RECOVERY_COOKIE_NAME : SESSION_COOKIE_NAME;
}

function hashCookieValue(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function assertValidDate(value: Date, label: string): void {
  if (!(value instanceof Date) || Number.isNaN(value.getTime())) {
    throw new TypeError(`${label} must be a valid Date`);
  }
}

function formatSetCookie(
  name: string,
  value: string,
  maxAgeSeconds: number,
): string {
  return `${name}=${value}; Max-Age=${maxAgeSeconds}; Secure; HttpOnly; SameSite=Strict; Path=${SESSION_COOKIE_PATH}`;
}

function isCanonicalSecret(secret: string): boolean {
  if (secret.length !== COOKIE_SECRET_LENGTH) {
    return false;
  }
  if (!COOKIE_SECRET_PATTERN.test(secret)) {
    return false;
  }
  const decoded = Buffer.from(secret, "base64url");
  return (
    decoded.length === COOKIE_SECRET_BYTES &&
    decoded.toString("base64url") === secret
  );
}

export class CookieAuthority {
  readonly processEpoch: string;

  constructor(options: CookieAuthorityOptions) {
    if (!options || typeof options !== "object") {
      throw new TypeError("CookieAuthority options must be an object");
    }
    if (!isWellFormedProcessEpoch(options.processEpoch)) {
      throw new TypeError(
        "CookieAuthority processEpoch must be an opaque 1-64 character token",
      );
    }
    this.processEpoch = options.processEpoch;
  }

  /** Mints either a session or recovery cookie bounded by absolute expiry. */
  mint(
    kind: CookieKind,
    expiresAtServer: Date,
    serverNow: Date,
  ): MintedCookie {
    if (kind !== "session" && kind !== "recovery") {
      throw new TypeError("Cookie kind must be `session` or `recovery`");
    }
    assertValidDate(expiresAtServer, "expiresAtServer");
    assertValidDate(serverNow, "serverNow");

    const remainingMs = expiresAtServer.getTime() - serverNow.getTime();
    // Flooring keeps Max-Age at or below the remaining absolute lifetime.
    const maxAgeSeconds = Math.max(0, Math.floor(remainingMs / 1000));
    const secret = randomBytes(COOKIE_SECRET_BYTES).toString("base64url");
    const value = `${COOKIE_VALUE_VERSION}.${this.processEpoch}.${secret}`;
    const hash = hashCookieValue(value);
    const name = cookieName(kind);
    return {
      kind,
      name,
      value,
      hash,
      maxAgeSeconds,
      setCookieHeader: formatSetCookie(name, value, maxAgeSeconds),
    };
  }

  mintSessionCookie(expiresAtServer: Date, serverNow: Date): MintedCookie {
    return this.mint("session", expiresAtServer, serverNow);
  }

  mintRecoveryCookie(expiresAtServer: Date, serverNow: Date): MintedCookie {
    return this.mint("recovery", expiresAtServer, serverNow);
  }

  /** Parses and validates one raw cookie value for the named kind. */
  parse(kind: CookieKind, rawValue: string): ParsedCookie | null {
    if (kind !== "session" && kind !== "recovery") {
      return null;
    }
    if (typeof rawValue !== "string") {
      return null;
    }
    const parts = rawValue.split(".");
    if (parts.length !== 3) {
      return null;
    }
    const [version, processEpoch, secret] = parts;
    if (version !== COOKIE_VALUE_VERSION) {
      return null;
    }
    if (!isWellFormedProcessEpoch(processEpoch)) {
      return null;
    }
    if (!isCanonicalSecret(secret)) {
      return null;
    }
    return {
      kind,
      name: cookieName(kind),
      value: rawValue,
      hash: hashCookieValue(rawValue),
      processEpoch,
      secret,
    };
  }

  /** Extracts both product cookies from a request `Cookie` header. */
  parseCookieHeader(header: string | null | undefined): ParsedCookieHeader {
    const result: ParsedCookieHeader = { session: null, recovery: null };
    if (typeof header !== "string" || header.length === 0) {
      return result;
    }
    for (const segment of header.split(";")) {
      const trimmed = segment.trim();
      if (trimmed.length === 0) {
        continue;
      }
      const separator = trimmed.indexOf("=");
      if (separator <= 0) {
        continue;
      }
      const name = trimmed.slice(0, separator).trim();
      const value = trimmed.slice(separator + 1).trim();
      if (name === SESSION_COOKIE_NAME) {
        result.session = this.parse("session", value);
      } else if (name === RECOVERY_COOKIE_NAME) {
        result.recovery = this.parse("recovery", value);
      }
    }
    return result;
  }

  /** Expires a cookie with Max-Age=0 and the same path and attributes. */
  expire(kind: CookieKind): string {
    if (kind !== "session" && kind !== "recovery") {
      throw new TypeError("Cookie kind must be `session` or `recovery`");
    }
    return formatSetCookie(cookieName(kind), "", 0);
  }

  expireSessionCookie(): string {
    return this.expire("session");
  }

  expireRecoveryCookie(): string {
    return this.expire("recovery");
  }

  expireAll(): { session: string; recovery: string } {
    return {
      session: this.expireSessionCookie(),
      recovery: this.expireRecoveryCookie(),
    };
  }
}
