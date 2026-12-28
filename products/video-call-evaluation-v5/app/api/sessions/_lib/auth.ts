/**
 * Rehearsal v5 — session cookie authentication for API routes
 * (MAMBO-57569-03-F4).
 *
 * Session-scoped routes authenticate with the hash-only session cookie;
 * recovery authenticates only with the recovery cookie. A missing, malformed,
 * unknown, or cross-session cookie fails closed with `session_not_found`; an
 * expired session fails with `session_expired`; and a cookie minted by another
 * process epoch fails with `process_loss` and signals that both stale cookies
 * must be cleared with `Max-Age=0`. No route fabricates continuity from a
 * stale cookie.
 */

import type {
  ApiFailure,
  SessionId,
  SessionRecord,
} from "../../../../lib/contracts";
import { apiFailure } from "../../../../lib/session/errors";
import type { ParsedCookie } from "../../../../lib/session/cookies";
import type { SessionRuntime } from "./runtime";

export type SessionCookieKind = "session" | "recovery";

export interface AuthenticatedSession {
  readonly ok: true;
  readonly parsed: ParsedCookie;
  readonly record: SessionRecord;
}

export interface SessionAuthenticationFailure {
  readonly ok: false;
  readonly failure: ApiFailure;
  /** True only for a process-loss cookie that must be cleared. */
  readonly clearCookies: boolean;
}

export type SessionAuthenticationResult =
  | AuthenticatedSession
  | SessionAuthenticationFailure;

export type ExistingSessionDetection =
  | { readonly kind: "none" }
  | { readonly kind: "exists" }
  | { readonly kind: "process_loss" };

function readCookieHeader(request: Request): string | null {
  try {
    return request.headers.get("cookie");
  } catch {
    return null;
  }
}

function notFoundFailure(): SessionAuthenticationFailure {
  return {
    ok: false,
    failure: apiFailure(
      "session_not_found",
      false,
      ["return_to_setup"],
      "Session was not found.",
    ),
    clearCookies: false,
  };
}

function expiredFailure(): SessionAuthenticationFailure {
  return {
    ok: false,
    failure: apiFailure(
      "session_expired",
      false,
      ["return_to_setup"],
      "Session has reached its absolute expiry.",
    ),
    clearCookies: false,
  };
}

function processLossFailure(): SessionAuthenticationFailure {
  return {
    ok: false,
    failure: apiFailure(
      "process_loss",
      false,
      ["return_to_setup"],
      "Session is not recoverable after process loss.",
    ),
    clearCookies: true,
  };
}

/**
 * Authenticates one session-scoped request against the named cookie kind and
 * the URL session id. Never consumes a capability and never mutates state.
 */
export function authenticateSessionCookie(
  runtime: SessionRuntime,
  request: Request,
  sessionId: SessionId,
  kind: SessionCookieKind,
): SessionAuthenticationResult {
  if (typeof sessionId !== "string" || sessionId.length === 0) {
    return notFoundFailure();
  }
  const parsedHeader = runtime.cookieAuthority.parseCookieHeader(
    readCookieHeader(request),
  );
  const parsed = kind === "recovery" ? parsedHeader.recovery : parsedHeader.session;
  if (parsed === null) {
    return notFoundFailure();
  }
  if (parsed.processEpoch !== runtime.repository.processEpoch) {
    return processLossFailure();
  }
  const resolution = runtime.repository.resolveCookie(parsed);
  if (!resolution.ok) {
    if (resolution.code === "process_loss") {
      return processLossFailure();
    }
    if (resolution.code === "session_expired") {
      return expiredFailure();
    }
    return notFoundFailure();
  }
  if (resolution.record.sessionId !== sessionId) {
    return notFoundFailure();
  }
  return { ok: true, parsed, record: resolution.record };
}

/**
 * Detects whether a `POST /api/sessions` request already carries a live
 * session (returning `exists`) or a stale cookie from another process epoch
 * (returning `process_loss`). Expired or unknown same-process cookies do not
 * block creating a fresh session.
 */
export function detectExistingSession(
  runtime: SessionRuntime,
  request: Request,
): ExistingSessionDetection {
  const parsedHeader = runtime.cookieAuthority.parseCookieHeader(
    readCookieHeader(request),
  );
  const parsedCookies = [parsedHeader.session, parsedHeader.recovery].filter(
    (parsed): parsed is ParsedCookie => parsed !== null,
  );
  let sawProcessLoss = false;
  for (const parsed of parsedCookies) {
    if (parsed.processEpoch !== runtime.repository.processEpoch) {
      sawProcessLoss = true;
      continue;
    }
    const resolution = runtime.repository.resolveCookie(parsed);
    if (resolution.ok) {
      return { kind: "exists" };
    }
  }
  return sawProcessLoss ? { kind: "process_loss" } : { kind: "none" };
}
