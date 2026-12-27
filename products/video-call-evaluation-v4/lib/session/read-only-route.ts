/**
 * Shared read-only route support for the two cookie-authenticated session
 * read endpoints:
 * - `POST /api/sessions/{id}/recovery` (committed `RecoveryView`)
 * - `GET /api/sessions/{id}/snapshot` (committed `SessionSnapshot`)
 *
 * Both endpoints share one read-only auth gate (session-bound recovery cookie
 * verification, no capability input), one typed error-envelope mapper, and
 * the same route-local fixed-window limiter mechanism with an injected clock
 * and deterministic key resolver. The two routes each instantiate their own
 * limiter bucket map so recovery (10/min/session) and snapshot (12/min/session)
 * never consume one another's budget.
 */

import type {
  ErrorCode,
  LifecycleAction,
  LimitView,
  Phase,
  ReadinessState,
} from "../contracts";
import { RECOVERY_COOKIE_NAME } from "../capability/recovery";
import {
  canRetryEvaluation,
  DEFAULT_MAX_EVALUATION_RETRIES,
  LIFECYCLE_TRANSITION_TABLE,
  parseSessionInstantMs,
} from "./lifecycle";
import type { SessionRecord } from "./lifecycle";
import {
  capabilityChain,
  recoveryAuthority,
  runtimeNowMs,
  sessionRepository,
} from "./runtime";
import { SpendAuthority, type TariffLookup } from "../spend/authority";

/** Maximum accepted session-id length; the HTTP path segment is untrusted. */
const MAX_SESSION_ID_LENGTH = 128;

/** Safe session-id alphabet; rejects empty, whitespace, slash, traversal ids. */
const SESSION_ID_PATTERN = /^[A-Za-z0-9._:-]+$/;

/** N-04 request cap: read-only route request bodies are at most 32 KiB. */
const MAX_BODY_BYTES = 32_768;

/** Fixed window length in milliseconds. */
const RATE_LIMIT_WINDOW_MS = 60_000;

/**
 * Process-local bound on live rate-limit keys. When this many live keys are
 * tracked, an unseen key fails closed instead of growing the map.
 */
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;

/** Responses carry session state or a typed error and must never be cached. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

/** Phases that must never expose a usable head capability. */
const NO_HEAD_PHASES: ReadonlySet<Phase> = new Set<Phase>([
  "unsettled",
  "expired",
  "lost",
]);

/**
 * Typed read-only route error surface. Every code maps to one deterministic
 * HTTP status (400/401/404/410/429/500). The shared taxonomy carries no
 * infrastructure code, so `READ_FAILED` is route-local, matching the create
 * route's route-local 500 posture; it is never used for a client error.
 */
export type ReadOnlyRouteErrorCode =
  | Extract<
      ErrorCode,
      | "MALFORMED_INPUT"
      | "RECOVERY_AUTH_INVALID"
      | "RECOVERY_RATE_LIMITED"
      | "SESSION_NOT_FOUND"
      | "SESSION_EXPIRED"
      | "SESSION_LOST"
    >
  | "READ_FAILED";

type ReadOnlyRouteErrorStatus = 400 | 401 | 404 | 410 | 429 | 500;

type ReadOnlyRouteErrorEnvelope = {
  readonly error: { readonly code: ReadOnlyRouteErrorCode };
};

const ERROR_STATUS_BY_CODE: Readonly<
  Record<ReadOnlyRouteErrorCode, ReadOnlyRouteErrorStatus>
> = Object.freeze({
  MALFORMED_INPUT: 400,
  RECOVERY_AUTH_INVALID: 401,
  SESSION_NOT_FOUND: 404,
  SESSION_EXPIRED: 410,
  SESSION_LOST: 410,
  RECOVERY_RATE_LIMITED: 429,
  READ_FAILED: 500,
});

type UnknownRecord = Record<string, unknown>;

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Map a typed failure to the committed read-only error envelope. */
export function readOnlyErrorResponse(code: ReadOnlyRouteErrorCode): Response {
  const envelope: ReadOnlyRouteErrorEnvelope = { error: { code } };
  return Response.json(envelope, {
    status: ERROR_STATUS_BY_CODE[code],
    headers: NO_STORE_HEADERS,
  });
}

/** Route context as supplied by Next.js dynamic route handlers. */
export type ReadOnlyRouteContext = {
  readonly params?: Promise<{ readonly id?: unknown }> | { readonly id?: unknown };
};

/**
 * Validate the untrusted `{id}` path segment before any limiter or authority
 * lookup. Returns the exact id string, or `null` for a missing, empty,
 * oversized, or unsafe id.
 */
export async function readReadOnlySessionId(
  context: ReadOnlyRouteContext,
): Promise<string | null> {
  const contextValue: unknown = context;
  if (!isRecord(contextValue)) return null;
  let paramsValue: unknown;
  try {
    paramsValue = await contextValue.params;
  } catch {
    return null;
  }
  if (!isRecord(paramsValue)) return null;
  const id = paramsValue.id;
  if (typeof id !== "string") return null;
  if (id.length === 0 || id.length > MAX_SESSION_ID_LENGTH) return null;
  if (!SESSION_ID_PATTERN.test(id)) return null;
  if (id === "." || id === "..") return null;
  return id;
}

/**
 * Extract the single session-bound recovery cookie value from the `Cookie`
 * header. Missing, empty, or duplicate `recovery` entries fail closed as
 * `null`; the value is never read from the URL, query string, or body.
 */
export function readRecoveryCookieValue(request: Request): string | null {
  const header = request.headers.get("cookie");
  if (header === null) return null;
  const matches: string[] = [];
  for (const part of header.split(";")) {
    const trimmed = part.trim();
    if (trimmed.length === 0) continue;
    const separator = trimmed.indexOf("=");
    if (separator <= 0) continue;
    const name = trimmed.slice(0, separator).trim();
    if (name !== RECOVERY_COOKIE_NAME) continue;
    matches.push(trimmed.slice(separator + 1).trim());
  }
  if (matches.length !== 1) return null;
  const value = matches[0];
  return value.length === 0 ? null : value;
}

type RouteRateLimitTestSeams = {
  readonly resolveSessionKey?: (sessionId: string, request: Request) => unknown;
  readonly resolveRateLimitKey?: (
    sessionId: string,
    request: Request,
  ) => unknown;
  readonly resolveKey?: (sessionId: string, request: Request) => unknown;
  readonly resolveClientKey?: (request: Request) => unknown;
};

function readRouteSeams(
  globalKeys: readonly string[],
): RouteRateLimitTestSeams | undefined {
  if (process.env.NODE_ENV === "production") return undefined;
  for (const globalKey of globalKeys) {
    const candidate = (globalThis as UnknownRecord)[globalKey];
    if (typeof candidate === "object" && candidate !== null) {
      return candidate as RouteRateLimitTestSeams;
    }
  }
  return undefined;
}

/**
 * Route-local deterministic key resolver. An injected resolver may supply a
 * key; when it returns no non-empty string (or throws) resolution falls closed
 * to the validated session id. Client-controlled headers, including
 * `X-Forwarded-For`, are never read.
 */
function resolveRateLimitKey(
  sessionId: string,
  request: Request,
  seamGlobalKeys: readonly string[],
): string {
  const seams = readRouteSeams(seamGlobalKeys);
  if (seams !== undefined) {
    const attempts: Array<() => unknown> = [];
    if (typeof seams.resolveSessionKey === "function") {
      attempts.push(() => seams.resolveSessionKey?.(sessionId, request));
    }
    if (typeof seams.resolveRateLimitKey === "function") {
      attempts.push(() => seams.resolveRateLimitKey?.(sessionId, request));
    }
    if (typeof seams.resolveKey === "function") {
      attempts.push(() => seams.resolveKey?.(sessionId, request));
    }
    if (typeof seams.resolveClientKey === "function") {
      attempts.push(() => seams.resolveClientKey?.(request));
    }
    for (const attempt of attempts) {
      let resolved: unknown;
      try {
        resolved = attempt();
      } catch {
        resolved = undefined;
      }
      if (typeof resolved === "string") {
        const trimmed = resolved.trim();
        if (trimmed.length > 0) return `resolved:${trimmed}`;
      }
    }
  }
  return `session:${sessionId}`;
}

export type FixedWindowRateLimiter = {
  readonly check: (
    sessionId: string,
    request: Request,
    nowMs: number,
  ) => boolean;
};

export type FixedWindowRateLimiterOptions = {
  readonly limit: number;
  readonly seamGlobalKeys: readonly string[];
};

type FixedWindowBucket = {
  readonly windowIndex: number;
  count: number;
};

/**
 * Create one route-local fixed-window limiter with its own private bucket map.
 * Windows are aligned fixed one-minute windows; the `(limit + 1)`th request in
 * a window is rejected. Expired buckets are swept on access, and when the
 * live-key cardinality bound is reached an unseen key fails closed.
 */
export function createFixedWindowRateLimiter(
  options: FixedWindowRateLimiterOptions,
): FixedWindowRateLimiter {
  const { limit, seamGlobalKeys } = options;
  const buckets = new Map<string, FixedWindowBucket>();

  return {
    check(sessionId: string, request: Request, nowMs: number): boolean {
      const windowIndex = Math.floor(nowMs / RATE_LIMIT_WINDOW_MS);
      for (const [key, bucket] of buckets) {
        if (bucket.windowIndex !== windowIndex) buckets.delete(key);
      }

      const key = resolveRateLimitKey(sessionId, request, seamGlobalKeys);
      const bucket = buckets.get(key);
      if (bucket !== undefined) {
        if (bucket.count >= limit) return false;
        bucket.count += 1;
        return true;
      }

      if (buckets.size >= RATE_LIMIT_MAX_LIVE_KEYS) return false;
      buckets.set(key, { windowIndex, count: 1 });
      return true;
    },
  };
}

export type ReadOnlyAuthFailure = {
  readonly ok: false;
  readonly response: Response;
};

export type ReadOnlyAuthSuccess = {
  readonly ok: true;
  readonly sessionId: string;
  readonly nowMs: number;
};

/**
 * Read-only auth gate shared by recovery and snapshot: validate the `{id}`
 * path segment, apply the route-local limiter, then require the session-bound
 * recovery cookie. Every failure returns a typed envelope with no capability
 * or cookie material.
 */
export async function authorizeReadOnlyRequest(
  request: Request,
  context: ReadOnlyRouteContext,
  limiter: FixedWindowRateLimiter,
): Promise<ReadOnlyAuthFailure | ReadOnlyAuthSuccess> {
  const sessionId = await readReadOnlySessionId(context);
  if (sessionId === null) {
    return { ok: false, response: readOnlyErrorResponse("MALFORMED_INPUT") };
  }

  const nowMs = runtimeNowMs();
  if (!limiter.check(sessionId, request, nowMs)) {
    return { ok: false, response: readOnlyErrorResponse("RECOVERY_RATE_LIMITED") };
  }

  const cookieValue = readRecoveryCookieValue(request);
  if (cookieValue === null) {
    return { ok: false, response: readOnlyErrorResponse("RECOVERY_AUTH_INVALID") };
  }

  let verified = false;
  try {
    verified = recoveryAuthority.verifyRecoveryCookie(sessionId, cookieValue);
  } catch {
    verified = false;
  }
  if (!verified) {
    return { ok: false, response: readOnlyErrorResponse("RECOVERY_AUTH_INVALID") };
  }

  return { ok: true, sessionId, nowMs };
}

const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

/**
 * Recovery accepts no capability input. A request carrying any non-empty body
 * other than an empty JSON object is malformed; the body is read with the
 * N-04 byte cap enforced and is never interpreted as a capability fallback.
 */
export async function isRecoveryRequestBodyAcceptable(
  request: Request,
): Promise<boolean> {
  const declaredLength = request.headers.get("content-length");
  if (declaredLength !== null) {
    const declared = Number(declaredLength);
    if (!Number.isInteger(declared) || declared < 0) return false;
    if (declared > MAX_BODY_BYTES) return false;
  }

  if (request.body === null) return true;

  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let totalBytes = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value === undefined) continue;
      totalBytes += value.byteLength;
      if (totalBytes > MAX_BODY_BYTES) {
        await reader.cancel();
        return false;
      }
      chunks.push(value);
    }
  } catch {
    return false;
  } finally {
    reader.releaseLock();
  }

  if (totalBytes === 0) return true;

  const body = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    body.set(chunk, offset);
    offset += chunk.byteLength;
  }

  let text: string;
  try {
    text = UTF8_DECODER.decode(body);
  } catch {
    return false;
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return false;
  }
  if (!isRecord(parsed)) return false;
  return Object.keys(parsed).length === 0;
}

/** Committed `LifecycleAction` participants in canonical contract order. */
const PARTICIPANT_ACTIONS: readonly LifecycleAction[] = Object.freeze([
  "start",
  "end",
  "request_evaluation",
  "retry_evaluation",
]);

/**
 * Derive `allowedNextActions` from the authoritative C4 transition table for
 * the session phase: only participant actions with a legal edge, respecting
 * the evaluation retry ceiling. Terminal and `unsettled` phases yield `[]`.
 */
function allowedNextActionsFor(session: SessionRecord): LifecycleAction[] {
  const actions: LifecycleAction[] = [];
  for (const action of PARTICIPANT_ACTIONS) {
    const matched = LIFECYCLE_TRANSITION_TABLE.find(
      (entry) => entry.from === session.phase && entry.action === action,
    );
    if (matched === undefined) continue;
    if (
      matched.requiresRetryAvailable &&
      !canRetryEvaluation(session, DEFAULT_MAX_EVALUATION_RETRIES)
    ) {
      continue;
    }
    actions.push(action);
  }
  return actions;
}

/**
 * No usage intake exists at this tree state, so no tariff can be resolved
 * while deriving the read-only limit view; C6 still owns elapsed time,
 * duration, spend cap, and warning/cutoff derivation.
 */
const READ_ONLY_TARIFF_LOOKUP: TariffLookup = () => undefined;

function deriveReadOnlyLimits(
  session: SessionRecord,
  nowMs: number,
): LimitView {
  const startedAtMs = parseSessionInstantMs(session.createdAt);
  if (startedAtMs === null || !Number.isFinite(nowMs)) {
    throw new RangeError(
      "read-only limit derivation requires valid server instants",
    );
  }
  const spendAuthority = new SpendAuthority({
    sessionId: session.sessionId,
    durationMinutes: session.bounds.durationMinutes,
    spendCapDollars: session.bounds.spendCapDollars,
    startedAt: new Date(startedAtMs),
    tariffLookup: READ_ONLY_TARIFF_LOOKUP,
  });
  const limits = spendAuthority.deriveLimits(new Date(nowMs));
  return {
    elapsedSeconds: limits.elapsedSeconds,
    durationSeconds: limits.durationSeconds,
    trustedSpendDollars: limits.trustedSpendDollars,
    spendCapDollars: limits.spendCapDollars,
    inFlightAttributableDollars: limits.inFlightAttributableDollars,
    warning: limits.warning,
    cutoffReached: limits.cutoffReached,
  };
}

export type ReadOnlySessionView = {
  readonly session: SessionRecord;
  readonly headCapability: string | null;
  readonly chainEpoch: number;
  readonly limits: LimitView;
  readonly allowedNextActions: LifecycleAction[];
  readonly readinessState: ReadinessState;
};

export type ReadOnlySessionLoadResult =
  | ({ readonly ok: true } & ReadOnlySessionView)
  | { readonly ok: false; readonly code: ReadOnlyRouteErrorCode };

function mapSessionLookupError(error: ErrorCode): ReadOnlyRouteErrorCode {
  switch (error) {
    case "SESSION_NOT_FOUND":
      return "SESSION_NOT_FOUND";
    case "SESSION_LOST":
      return "SESSION_LOST";
    case "SESSION_EXPIRED":
      return "SESSION_EXPIRED";
    case "MALFORMED_INPUT":
      return "MALFORMED_INPUT";
    default:
      return "READ_FAILED";
  }
}

/**
 * Read the C4 session authority and the C5 non-consuming head snapshot, then
 * derive the read-only limit view and allowed next actions. Never consumes,
 * rotates, or mutates capability or session state.
 */
export async function loadReadOnlySessionView(
  sessionId: string,
  nowMs: number,
): Promise<ReadOnlySessionLoadResult> {
  let sessionResult;
  try {
    sessionResult = sessionRepository.getSession(sessionId);
  } catch {
    return { ok: false, code: "READ_FAILED" };
  }
  if (!sessionResult.ok) {
    return { ok: false, code: mapSessionLookupError(sessionResult.error) };
  }
  const session = sessionResult.session;

  let headResult;
  try {
    headResult = await capabilityChain.readHeadForRecovery(sessionId);
  } catch {
    return { ok: false, code: "READ_FAILED" };
  }
  if (!headResult.ok) {
    return {
      ok: false,
      code:
        headResult.error === "MALFORMED_INPUT"
          ? "MALFORMED_INPUT"
          : "READ_FAILED",
    };
  }

  const headExpiresAtMs = parseSessionInstantMs(headResult.expiresAt);
  let headCapability: string | null = headResult.headCapability;
  const usable =
    headCapability !== null &&
    !NO_HEAD_PHASES.has(session.phase) &&
    headExpiresAtMs !== null &&
    nowMs < headExpiresAtMs;
  if (!usable) headCapability = null;

  let limits: LimitView;
  try {
    limits = deriveReadOnlyLimits(session, nowMs);
  } catch {
    return { ok: false, code: "READ_FAILED" };
  }

  return {
    ok: true,
    session,
    headCapability,
    chainEpoch: headResult.chainEpoch,
    limits,
    allowedNextActions: allowedNextActionsFor(session),
    // Admission requires a supported readiness decision (C7 create gate) and
    // C4 stores no readiness recheck state at this tree state.
    readinessState: "supported",
  };
}
