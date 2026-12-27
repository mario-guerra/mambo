/**
 * Session-bound retrieval route support — component C14 (MAMBO-4752-15-B).
 *
 * Shared auth gate, route-local 30 requests/min/session limiter, typed error
 * envelope mapping, and handler implementations for the two cookie-only
 * retrieval endpoints:
 * - `GET /api/sessions/{id}/report`
 * - `GET /api/sessions/{id}/evidence/{evidenceId}`
 *
 * Auth order is deterministic and fail-closed: malformed path/query/body
 * (`400 MALFORMED_INPUT`) -> limiter (`429 RATE_LIMITED`) -> session-bound
 * recovery cookie (`401 RECOVERY_AUTH_INVALID`) -> C4 session authority
 * (`404 SESSION_NOT_FOUND`, `410 SESSION_LOST`, `410 SESSION_EXPIRED`) ->
 * read-only retention lookup (`410 REPORT_EXPIRED` / `404 REPORT_UNAVAILABLE`;
 * `410 EVIDENCE_INVALID {reason: "expired"}` / `404 EVIDENCE_INVALID {reason:
 * "unavailable"}`). No capability input, query fallback, or body is accepted.
 *
 * Every response (success or error) carries `Cache-Control: no-store` and
 * never echoes a cookie value, capability, or request payload. Retrieval
 * never mutates session, capability, recovery, or retention expiry state, and
 * never reads the operational journal into authority.
 *
 * Route-injection seams (non-production only, matching the existing read-only
 * route convention): install an object on one of the
 * `RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS` globals with optional `nowMs()`
 * (deterministic clock, honored by the shared server clock), `rateLimiter`
 * (`{ check(sessionId, request, nowMs) }`), `verifyRecoveryCookie(sessionId,
 * cookieValue)`, and `store` (a `RetentionStore`-shaped object).
 */

import type { ErrorCode, EvidenceRecord } from "../contracts";
import { recoveryAuthority, runtimeNowMs, sessionRepository } from "../session/runtime";
import { RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS } from "../session/runtime";
import {
  createFixedWindowRateLimiter,
  readRecoveryCookieValue,
} from "../session/read-only-route";
import {
  projectEvidenceRecord,
  projectReport,
  retentionStore,
} from "./expiry";
import type {
  EvidenceRetrievalResult,
  ReportRetrievalResult,
  RetentionStore,
} from "./expiry";

/** N-05 retrieval limit: 30 requests per session per fixed minute. */
export const RETRIEVAL_RATE_LIMIT_PER_WINDOW = 30;

const MAX_PATH_SEGMENT_LENGTH = 128;
const PATH_SEGMENT_PATTERN = /^[A-Za-z0-9._:-]+$/;

/** Every retrieval response must never be cached. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

/**
 * Typed retrieval route error codes. All but `REPORT_UNAVAILABLE` and
 * `RETRIEVAL_FAILED` come verbatim from the shared C0 `ErrorCode` taxonomy;
 * `REPORT_UNAVAILABLE` is the parked never-available report branch (see
 * `docs/reports/mambo-4752-15-b-contract-verification.md`) and
 * `RETRIEVAL_FAILED` matches the existing route-local 500 posture.
 */
export type RetrievalRouteErrorCode =
  | Extract<
      ErrorCode,
      | "MALFORMED_INPUT"
      | "RECOVERY_AUTH_INVALID"
      | "RATE_LIMITED"
      | "SESSION_NOT_FOUND"
      | "SESSION_LOST"
      | "SESSION_EXPIRED"
      | "REPORT_EXPIRED"
    >
  | "REPORT_UNAVAILABLE"
  | "RETRIEVAL_FAILED";

const STATUS_BY_CODE: Readonly<Record<RetrievalRouteErrorCode, number>> =
  Object.freeze({
    MALFORMED_INPUT: 400,
    RECOVERY_AUTH_INVALID: 401,
    RATE_LIMITED: 429,
    SESSION_NOT_FOUND: 404,
    SESSION_LOST: 410,
    SESSION_EXPIRED: 410,
    REPORT_EXPIRED: 410,
    REPORT_UNAVAILABLE: 404,
    RETRIEVAL_FAILED: 500,
  });

/** Typed rejection reason for the evidence retrieval endpoint. */
export type EvidenceRouteInvalidReason = "expired" | "unavailable";

/** Validity facts carried alongside the redacted evidence record. */
export type EvidenceValidityFacts = {
  readonly valid: true;
  readonly evaluatedAt: string;
  readonly expiresAt: string;
};

/** `200 OK` body of `GET /api/sessions/{id}/evidence/{evidenceId}`. */
export type EvidenceRetrievalResponse = {
  readonly schema_version: "evidence.v1";
  readonly evidence: EvidenceRecord;
  readonly validity: EvidenceValidityFacts;
};

/** Route context as supplied by Next.js dynamic route handlers. */
export type RetrievalRouteContext = {
  readonly params?:
    | Promise<{ readonly id?: unknown; readonly evidenceId?: unknown }>
    | { readonly id?: unknown; readonly evidenceId?: unknown };
};

type UnknownRecord = Record<string, unknown>;

function isUnknownRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function jsonNoStore(body: unknown, status: number): Response {
  return Response.json(body, { status, headers: NO_STORE_HEADERS });
}

/** Build the typed retrieval error envelope for a taxonomy code. */
export function retrievalErrorResponse(
  code: RetrievalRouteErrorCode,
): Response {
  return jsonNoStore({ error: { code } }, STATUS_BY_CODE[code]);
}

/** Build the typed evidence error envelope (`EVIDENCE_INVALID {reason}`). */
export function evidenceInvalidErrorResponse(
  reason: EvidenceRouteInvalidReason,
): Response {
  return jsonNoStore(
    { error: { code: "EVIDENCE_INVALID", reason } },
    reason === "expired" ? 410 : 404,
  );
}

/** Injectable non-production route seams (see module header). */
export type RetrievalRouteTestSeams = {
  readonly nowMs?: () => unknown;
  readonly verifyRecoveryCookie?: (
    sessionId: string,
    cookieValue: string,
  ) => unknown;
  readonly rateLimiter?: {
    readonly check?: (
      sessionId: string,
      request: Request,
      nowMs: number,
    ) => unknown;
  };
  readonly store?: unknown;
};

function readRouteSeams(): RetrievalRouteTestSeams | undefined {
  if (process.env.NODE_ENV === "production") return undefined;
  for (const globalKey of RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS) {
    const candidate = (globalThis as UnknownRecord)[globalKey];
    if (isUnknownRecord(candidate)) {
      return candidate as RetrievalRouteTestSeams;
    }
  }
  return undefined;
}

function isRetentionStoreLike(value: unknown): value is RetentionStore {
  return (
    isUnknownRecord(value) &&
    typeof value.getReport === "function" &&
    typeof value.getEvidence === "function"
  );
}

function resolveStore(seams: RetrievalRouteTestSeams | undefined): RetentionStore {
  if (seams !== undefined && isRetentionStoreLike(seams.store)) {
    return seams.store;
  }
  return retentionStore;
}

const sharedRetrievalRateLimiter = createFixedWindowRateLimiter({
  limit: RETRIEVAL_RATE_LIMIT_PER_WINDOW,
  seamGlobalKeys: RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS,
});

function checkRateLimit(
  sessionId: string,
  request: Request,
  nowMs: number,
  seams: RetrievalRouteTestSeams | undefined,
): boolean {
  const custom = seams?.rateLimiter;
  if (custom !== undefined && typeof custom.check === "function") {
    try {
      return custom.check(sessionId, request, nowMs) === true;
    } catch {
      return false;
    }
  }
  return sharedRetrievalRateLimiter.check(sessionId, request, nowMs);
}

function verifyRecoveryCookie(
  sessionId: string,
  cookieValue: string,
  seams: RetrievalRouteTestSeams | undefined,
): boolean {
  const custom = seams?.verifyRecoveryCookie;
  if (typeof custom === "function") {
    try {
      return custom(sessionId, cookieValue) === true;
    } catch {
      return false;
    }
  }
  try {
    return recoveryAuthority.verifyRecoveryCookie(sessionId, cookieValue) === true;
  } catch {
    return false;
  }
}

function readPathSegment(value: unknown): string | null {
  if (typeof value !== "string") return null;
  if (value.length === 0 || value.length > MAX_PATH_SEGMENT_LENGTH) return null;
  if (!PATH_SEGMENT_PATTERN.test(value)) return null;
  if (value === "." || value === "..") return null;
  return value;
}

async function readRetrievalParams(
  context: unknown,
): Promise<UnknownRecord | null> {
  if (!isUnknownRecord(context)) return null;
  let params: unknown;
  try {
    params = await (context as { readonly params?: unknown }).params;
  } catch {
    return null;
  }
  if (!isUnknownRecord(params)) return null;
  return params;
}

/**
 * Retrieval routes accept no query string and no request body: a capability
 * or token supplied through the URL cannot act as an auth fallback, and an
 * unknown query is malformed input under strict validation.
 */
function hasDisallowedRequestInput(request: Request): boolean {
  let url: URL;
  try {
    url = new URL(request.url);
  } catch {
    return true;
  }
  if (url.search.length > 0) return true;
  if (request.body !== null) return true;
  return false;
}

type AuthorizedRetrieval = {
  readonly ok: true;
  readonly sessionId: string;
  readonly evidenceId: string | null;
  readonly nowMs: number;
  readonly store: RetentionStore;
};

type DeniedRetrieval = {
  readonly ok: false;
  readonly response: Response;
};

async function authorizeRetrieval(
  request: Request,
  context: RetrievalRouteContext,
  options: { readonly requireEvidenceId: boolean },
): Promise<AuthorizedRetrieval | DeniedRetrieval> {
  const deny = (response: Response): DeniedRetrieval => ({
    ok: false,
    response,
  });

  const params = await readRetrievalParams(context);
  if (params === null) {
    return deny(retrievalErrorResponse("MALFORMED_INPUT"));
  }
  const sessionId = readPathSegment(params.id);
  if (sessionId === null) {
    return deny(retrievalErrorResponse("MALFORMED_INPUT"));
  }
  let evidenceId: string | null = null;
  if (options.requireEvidenceId) {
    evidenceId = readPathSegment(params.evidenceId);
    if (evidenceId === null) {
      return deny(retrievalErrorResponse("MALFORMED_INPUT"));
    }
  }
  if (hasDisallowedRequestInput(request)) {
    return deny(retrievalErrorResponse("MALFORMED_INPUT"));
  }

  const nowMs = runtimeNowMs();
  if (typeof nowMs !== "number" || !Number.isFinite(nowMs)) {
    return deny(retrievalErrorResponse("RETRIEVAL_FAILED"));
  }

  const seams = readRouteSeams();
  if (!checkRateLimit(sessionId, request, nowMs, seams)) {
    return deny(retrievalErrorResponse("RATE_LIMITED"));
  }

  const cookieValue = readRecoveryCookieValue(request);
  if (cookieValue === null) {
    return deny(retrievalErrorResponse("RECOVERY_AUTH_INVALID"));
  }
  if (!verifyRecoveryCookie(sessionId, cookieValue, seams)) {
    return deny(retrievalErrorResponse("RECOVERY_AUTH_INVALID"));
  }

  let sessionResult: ReturnType<typeof sessionRepository.getSession>;
  try {
    sessionResult = sessionRepository.getSession(sessionId);
  } catch {
    return deny(retrievalErrorResponse("RETRIEVAL_FAILED"));
  }
  if (!sessionResult.ok) {
    switch (sessionResult.error) {
      case "SESSION_NOT_FOUND":
        return deny(retrievalErrorResponse("SESSION_NOT_FOUND"));
      case "SESSION_LOST":
        return deny(retrievalErrorResponse("SESSION_LOST"));
      case "SESSION_EXPIRED":
        return deny(retrievalErrorResponse("SESSION_EXPIRED"));
      case "MALFORMED_INPUT":
        return deny(retrievalErrorResponse("MALFORMED_INPUT"));
      default:
        return deny(retrievalErrorResponse("RETRIEVAL_FAILED"));
    }
  }
  const { phase } = sessionResult.session;
  if (phase === "lost") {
    return deny(retrievalErrorResponse("SESSION_LOST"));
  }
  if (phase === "expired") {
    return deny(retrievalErrorResponse("SESSION_EXPIRED"));
  }

  return {
    ok: true,
    sessionId,
    evidenceId,
    nowMs,
    store: resolveStore(seams),
  };
}

/**
 * `GET /api/sessions/{id}/report` handler: session-bound, read-only, and
 * never extending expiry. A never-available report (session exists and is
 * live but no report was ever stored or expired for it) is the parked branch
 * returning the route-local `404 REPORT_UNAVAILABLE`; it never emits a
 * misleading `REPORT_EXPIRED` or session code.
 */
export async function handleReportRetrieval(
  request: Request,
  context: RetrievalRouteContext,
): Promise<Response> {
  const auth = await authorizeRetrieval(request, context, {
    requireEvidenceId: false,
  });
  if (!auth.ok) return auth.response;

  let result: ReportRetrievalResult;
  try {
    result = auth.store.getReport(auth.sessionId, auth.nowMs);
  } catch {
    return retrievalErrorResponse("RETRIEVAL_FAILED");
  }
  if (result.status === "expired") {
    return retrievalErrorResponse("REPORT_EXPIRED");
  }
  if (result.status === "unavailable") {
    return retrievalErrorResponse("REPORT_UNAVAILABLE");
  }

  const projected = projectReport(result.report);
  if (projected === null || projected.report.sessionId !== auth.sessionId) {
    return retrievalErrorResponse("RETRIEVAL_FAILED");
  }
  return jsonNoStore(projected.report, 200);
}

/**
 * `GET /api/sessions/{id}/evidence/{evidenceId}` handler: returns only the
 * redacted evidence record and its validity facts for the path session. An
 * evidence id from another session or an unknown id is indistinguishable from
 * unavailable (`404 EVIDENCE_INVALID {reason: "unavailable"}`).
 */
export async function handleEvidenceRetrieval(
  request: Request,
  context: RetrievalRouteContext,
): Promise<Response> {
  const auth = await authorizeRetrieval(request, context, {
    requireEvidenceId: true,
  });
  if (!auth.ok) return auth.response;
  const evidenceId = auth.evidenceId;
  if (evidenceId === null) {
    return retrievalErrorResponse("MALFORMED_INPUT");
  }

  let result: EvidenceRetrievalResult;
  try {
    result = auth.store.getEvidence(auth.sessionId, evidenceId, auth.nowMs);
  } catch {
    return retrievalErrorResponse("RETRIEVAL_FAILED");
  }
  if (result.status === "expired") {
    return evidenceInvalidErrorResponse("expired");
  }
  if (result.status === "unavailable") {
    return evidenceInvalidErrorResponse("unavailable");
  }

  const record = projectEvidenceRecord(result.record);
  if (record === null || record.sessionId !== auth.sessionId) {
    return evidenceInvalidErrorResponse("unavailable");
  }

  const body: EvidenceRetrievalResponse = {
    schema_version: "evidence.v1",
    evidence: record,
    validity: {
      valid: true,
      evaluatedAt: new Date(auth.nowMs).toISOString(),
      expiresAt: record.expiresAt,
    },
  };
  return jsonNoStore(body, 200);
}
