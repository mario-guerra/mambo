/**
 * Rehearsal v5 — session authority failures (MAMBO-57569-03-F2).
 *
 * The frozen `SessionAuthority` contract returns success payloads; every
 * rejected operation rejects its promise with a `SessionAuthorityError`
 * carrying a closed `ApiFailure` envelope (`code`, `retryable`, `nextActions`,
 * and a safe non-sensitive `message`). Failure messages never echo a
 * capability value, recovery cookie, session cookie, raw media, or topic text.
 */

import type { ApiFailure, ErrorCode, NextAction } from "../contracts";

/** Builds one closed `ApiFailure` envelope with a safe message. */
export function apiFailure(
  code: ErrorCode,
  retryable: boolean,
  nextActions: readonly NextAction[],
  message: string,
): ApiFailure {
  return {
    ok: false,
    error: {
      code,
      retryable,
      nextActions: [...nextActions],
      message,
    },
  };
}

/** Rejected session-authority operation carrying its `ApiFailure` envelope. */
export class SessionAuthorityError extends Error {
  readonly failure: ApiFailure;

  constructor(failure: ApiFailure) {
    super(failure.error.message);
    this.name = "SessionAuthorityError";
    this.failure = failure;
  }

  get code(): ErrorCode {
    return this.failure.error.code;
  }

  get retryable(): boolean {
    return this.failure.error.retryable;
  }

  get nextActions(): readonly NextAction[] {
    return this.failure.error.nextActions;
  }
}

export function isSessionAuthorityError(
  value: unknown,
): value is SessionAuthorityError {
  return value instanceof SessionAuthorityError;
}
