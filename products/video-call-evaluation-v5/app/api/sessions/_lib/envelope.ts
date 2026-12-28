/**
 * Rehearsal v5 — session route response envelope mapping (MAMBO-57569-03-F4).
 *
 * Every session route emits one frozen `ApiSuccess` or `ApiFailure` envelope
 * from `lib/contracts/index.ts`, mapped to a single HTTP status per closed
 * `ErrorCode`, and every response carries `Cache-Control: no-store`. The
 * mapping is exhaustive over the contract's closed `ErrorCode` set, so a new
 * code cannot compile without an explicit status assignment.
 */

import {
  ERROR_CODES,
  NEXT_ACTIONS,
  NO_STORE_CACHE_CONTROL,
} from "../../../../lib/contracts";
import type {
  ApiFailure,
  ApiSuccess,
  ErrorCode,
  NextAction,
} from "../../../../lib/contracts";
import {
  apiFailure,
  isSessionAuthorityError,
} from "../../../../lib/session/errors";
import { isRelayGatewayError } from "../../../../lib/relay/errors";

/** Closed HTTP status mapping required for session routes. */
const ERROR_STATUS_BY_CODE = {
  malformed_request: 400,
  readiness_blocked: 403,
  session_exists: 409,
  invalid_capability: 403,
  evaluation_not_authorized: 409,
  retry_limit_reached: 429,
  recovery_rate_limited: 429,
  snapshot_rate_limited: 429,
  session_not_found: 404,
  session_expired: 410,
  process_loss: 410,
  relay_rejected: 403,
  report_not_ready: 409,
  report_expired: 410,
  internal_error: 500,
} as const satisfies Record<ErrorCode, number>;

const ERROR_CODE_SET: ReadonlySet<string> = new Set<string>(ERROR_CODES);
const NEXT_ACTION_SET: ReadonlySet<string> = new Set<string>(NEXT_ACTIONS);

/** Optional response decorations shared by success and failure helpers. */
export interface ResponseOptions {
  /** Override success status; failures always use the closed error mapping. */
  readonly status?: number;
  /** Plain `Set-Cookie` header values appended in order. */
  readonly setCookies?: readonly string[];
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isClosedErrorCode(value: unknown): value is ErrorCode {
  return typeof value === "string" && ERROR_CODE_SET.has(value);
}

function isClosedNextAction(value: unknown): value is NextAction {
  return typeof value === "string" && NEXT_ACTION_SET.has(value);
}

/** True only when the failure is a closed `ApiFailure` envelope. */
export function isClosedFailure(value: unknown): value is ApiFailure {
  if (!isPlainRecord(value) || value.ok !== false) {
    return false;
  }
  const error = value.error;
  if (!isPlainRecord(error)) {
    return false;
  }
  if (!isClosedErrorCode(error.code) || typeof error.retryable !== "boolean") {
    return false;
  }
  if (typeof error.message !== "string" || error.message.length === 0) {
    return false;
  }
  if (
    !Array.isArray(error.nextActions) ||
    error.nextActions.length === 0 ||
    !error.nextActions.every(isClosedNextAction)
  ) {
    return false;
  }
  return true;
}

function buildHeaders(setCookies: readonly string[] | undefined): Headers {
  const headers = new Headers();
  headers.set("Cache-Control", NO_STORE_CACHE_CONTROL);
  for (const setCookie of setCookies ?? []) {
    headers.append("Set-Cookie", setCookie);
  }
  return headers;
}

function internalFailure(): ApiFailure {
  return apiFailure(
    "internal_error",
    false,
    ["none"],
    "An unexpected server error occurred.",
  );
}

/** Builds the single frozen success envelope with no-store headers. */
export function successResponse<T>(
  data: T,
  options: ResponseOptions = {},
): Response {
  const body: ApiSuccess<T> = { ok: true, data };
  return Response.json(body, {
    status: options.status ?? 200,
    headers: buildHeaders(options.setCookies),
  });
}

/**
 * Builds the single frozen failure envelope with its closed status mapping.
 * A non-closed failure is replaced by a safe `internal_error` response so a
 * malformed producer can never leak an unclosed code or next action.
 */
export function failureResponse(
  failure: ApiFailure,
  options: ResponseOptions = {},
): Response {
  const closed = isClosedFailure(failure) ? failure : internalFailure();
  return Response.json(closed, {
    status: ERROR_STATUS_BY_CODE[closed.error.code],
    headers: buildHeaders(options.setCookies),
  });
}

/** Maps a typed session/relay rejection to its closed envelope; else 500. */
export function failureResponseFromError(error: unknown): Response {
  if (isSessionAuthorityError(error)) {
    return failureResponse(error.failure);
  }
  if (isRelayGatewayError(error)) {
    return failureResponse(error.failure);
  }
  return internalErrorResponse();
}

/** Safe 500 `internal_error` response for unbound or unexpected failures. */
export function internalErrorResponse(): Response {
  return failureResponse(internalFailure());
}
