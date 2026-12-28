import { describe, expect, it } from "vitest";

import {
  ERROR_CODES,
  NEXT_ACTIONS,
  NO_STORE_CACHE_CONTROL,
} from "../../../../lib/contracts";
import type { ApiFailure, ErrorCode } from "../../../../lib/contracts";
import { RelayGatewayError } from "../../../../lib/relay/errors";
import {
  SessionAuthorityError,
  apiFailure,
} from "../../../../lib/session/errors";
import {
  failureResponse,
  failureResponseFromError,
  internalErrorResponse,
  isClosedFailure,
  successResponse,
} from "./envelope";

const EXPECTED_STATUS: Record<ErrorCode, number> = {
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
};

describe("ResponseEnvelopeHelper failure mapping", () => {
  it.each(
    ERROR_CODES.map((code) => [code, EXPECTED_STATUS[code]] as const),
  )(
    "maps %s to status %i with the frozen failure envelope and no-store",
    async (code, expectedStatus) => {
      const failure = apiFailure(code, true, ["none"], "safe fixture message");

      const response = failureResponse(failure);

      expect(response.status).toBe(expectedStatus);
      expect(response.headers.get("Cache-Control")).toBe(
        NO_STORE_CACHE_CONTROL,
      );
      const body = (await response.json()) as ApiFailure;
      expect(body).toEqual(failure);
      expect(ERROR_CODES).toContain(body.error.code);
      expect(body.error.nextActions.every((action) =>
        (NEXT_ACTIONS as readonly string[]).includes(action),
      )).toBe(true);
    },
  );

  it("replaces a non-closed failure with a safe 500 internal_error envelope", async () => {
    const forged = {
      ok: false,
      error: {
        code: "not_a_closed_code",
        retryable: false,
        nextActions: ["not_a_closed_action"],
        message: "sensitive detail",
      },
    } as unknown as ApiFailure;

    const response = failureResponse(forged);

    expect(response.status).toBe(500);
    expect(response.headers.get("Cache-Control")).toBe(
      NO_STORE_CACHE_CONTROL,
    );
    const body = (await response.json()) as ApiFailure;
    expect(body.ok).toBe(false);
    expect(body.error.code).toBe("internal_error");
    expect(JSON.stringify(body)).not.toContain("sensitive detail");
    expect(isClosedFailure(body)).toBe(true);
  });
});

describe("ResponseEnvelopeHelper success mapping", () => {
  it("wraps data in the frozen success envelope with no-store and set-cookie headers", async () => {
    const response = successResponse(
      { accepted: true },
      { setCookies: ["first=one; Path=/api/sessions", "second=two; Path=/api/sessions"] },
    );

    expect(response.status).toBe(200);
    expect(response.headers.get("Cache-Control")).toBe(
      NO_STORE_CACHE_CONTROL,
    );
    expect(
      (response.headers as Headers & { getSetCookie(): string[] }).getSetCookie(),
    ).toEqual([
      "first=one; Path=/api/sessions",
      "second=two; Path=/api/sessions",
    ]);
    expect(await response.json()).toEqual({ ok: true, data: { accepted: true } });
  });
});

describe("ResponseEnvelopeHelper error conversion", () => {
  it("passes a typed SessionAuthorityError failure through its closed status", async () => {
    const failure = apiFailure(
      "invalid_capability",
      false,
      ["recover_session"],
      "Capability was rejected (duplicate).",
    );

    const response = failureResponseFromError(new SessionAuthorityError(failure));

    expect(response.status).toBe(403);
    expect(response.headers.get("Cache-Control")).toBe(
      NO_STORE_CACHE_CONTROL,
    );
    expect(await response.json()).toEqual(failure);
  });

  it("maps a RelayGatewayError to 403 relay_rejected", async () => {
    const response = failureResponseFromError(
      new RelayGatewayError("stale_generation"),
    );

    expect(response.status).toBe(403);
    const body = (await response.json()) as ApiFailure;
    expect(body.error.code).toBe("relay_rejected");
    expect(isClosedFailure(body)).toBe(true);
  });

  it("maps an unexpected error to a safe 500 internal_error without echoing it", async () => {
    const sentinel = "sentinel-unexpected-error-detail";

    const response = failureResponseFromError(new Error(sentinel));

    expect(response.status).toBe(500);
    expect(response.headers.get("Cache-Control")).toBe(
      NO_STORE_CACHE_CONTROL,
    );
    const body = (await response.json()) as ApiFailure;
    expect(body.error.code).toBe("internal_error");
    expect(body.error.nextActions).toEqual(["none"]);
    expect(JSON.stringify(body)).not.toContain(sentinel);
    expect(isClosedFailure(body)).toBe(true);
  });

  it("exposes internalErrorResponse as a closed no-store 500", async () => {
    const response = internalErrorResponse();
    expect(response.status).toBe(500);
    expect(response.headers.get("Cache-Control")).toBe(
      NO_STORE_CACHE_CONTROL,
    );
    expect(isClosedFailure(await response.json())).toBe(true);
  });
});
