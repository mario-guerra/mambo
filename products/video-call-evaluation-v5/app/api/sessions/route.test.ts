import { createHash } from "node:crypto";

import { describe, expect, it } from "vitest";

import {
  ERROR_CODES,
  NEXT_ACTIONS,
} from "../../../lib/contracts";
import type {
  ApiFailure,
  ErrorCode,
  RelayAcceptedResponse,
  RecoveryResponse,
  SessionCommandResponse,
  SessionCreationResponse,
  SnapshotResponse,
} from "../../../lib/contracts";
import { SESSION_MAX_TTL_MS } from "../../../lib/session/repository";
import { createSessionRecoveryHandler } from "./_lib/handler";
import {
  DEFAULT_CREATION_REQUEST,
  buildCookieHeader,
  buildRequest,
  createRouteTestRuntime,
  createSessionThroughRoute,
  createStubEvaluator,
  expectNoStore,
  extractSessionCookies,
  makeBlockedReadinessDecision,
  makeUsageEvent,
  readEnvelope,
  setCookieHeaders,
} from "./_support/harness";
import type { RouteTestHarness } from "./_support/harness";

const CONTROL_BOUND_BYTES = 2 * 1024 * 1024;
const RELAY_BOUND_BYTES = 4 * 1024 * 1024;

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

async function expectSuccess<T>(
  response: Response,
  expectedStatus = 200,
): Promise<T> {
  expect(response.status).toBe(expectedStatus);
  expect(response.headers.get("Cache-Control")).toBe("no-store");
  const body = await readEnvelope<T>(response);
  expect(body.ok).toBe(true);
  if (!body.ok) {
    throw new Error(`Expected success envelope, got ${body.error.code}`);
  }
  return body.data;
}

async function expectFailure(
  response: Response,
  expectedStatus: number,
  expectedCode: ErrorCode,
): Promise<ApiFailure> {
  expect(response.status).toBe(expectedStatus);
  expect(response.headers.get("Cache-Control")).toBe("no-store");
  const body = await readEnvelope<unknown>(response);
  expect(body.ok).toBe(false);
  if (body.ok) {
    throw new Error("Expected failure envelope");
  }
  expect(body.error.code).toBe(expectedCode);
  expect(ERROR_CODES).toContain(body.error.code);
  expect(body.error.nextActions.length).toBeGreaterThan(0);
  for (const action of body.error.nextActions) {
    expect(NEXT_ACTIONS).toContain(action);
  }
  expect(typeof body.error.retryable).toBe("boolean");
  expect(typeof body.error.message).toBe("string");
  return body;
}

function expectClearedCookies(setCookies: readonly string[]): void {
  expect(setCookies).toHaveLength(2);
  for (const header of setCookies) {
    expect(header).toContain("Max-Age=0");
    expect(header).toContain("Secure");
    expect(header).toContain("HttpOnly");
    expect(header).toContain("SameSite=Strict");
    expect(header).toContain("Path=/api/sessions");
  }
}

function createSeededIdGenerator(prefix: string): () => string {
  let counter = 0;
  return () => {
    counter += 1;
    return `${prefix}-${counter}`;
  };
}

describe("POST /api/sessions", () => {
  it("creates a session with an ApiSuccess envelope, exact reservation, and hardened hash-only cookies", async () => {
    const harness = createRouteTestRuntime();
    const response = await harness.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: DEFAULT_CREATION_REQUEST,
      }),
    );

    const data = await expectSuccess<SessionCreationResponse>(response);
    expectNoStore(response);
    expect(data.phase).toBe("created");
    expect(data.spendCapDollars).toBe(3);
    expect(data.bounds).toEqual({
      durationMinutes: 10,
      spendCapCents: 300,
      reservationCents: 300,
    });
    expect(data.sourceSelections).toEqual({
      microphone: true,
      camera: true,
      screen: false,
    });
    expect(data.authorizationGeneration).toBe(0);
    expect(
      harness.runtime.repository.capabilityKernel.isWellFormedValue(
        data.capability,
      ),
    ).toBe(true);

    const setCookies = setCookieHeaders(response);
    expect(setCookies).toHaveLength(2);
    for (const header of setCookies) {
      expect(header).toContain("Secure");
      expect(header).toContain("HttpOnly");
      expect(header).toContain("SameSite=Strict");
      expect(header).toContain("Path=/api/sessions");
      expect(header).toContain("Max-Age=");
    }
    const cookies = extractSessionCookies(response);

    const record = harness.runtime.repository.getSession(data.sessionId);
    expect(record).not.toBeNull();
    if (record === null) {
      return;
    }
    expect(record.recoveryCookieHash).toBe(sha256Hex(cookies.recovery));
    const capabilityHash =
      harness.runtime.repository.capabilityKernel.hash(data.capability);
    expect(record.capabilityChainHeadHash).toBe(capabilityHash);
    const storedCapability =
      harness.runtime.repository.getCapability(capabilityHash);
    expect(storedCapability).not.toBeNull();
    expect(storedCapability?.consumed).toBe(false);

    const serializedRecord = JSON.stringify(record);
    expect(serializedRecord).not.toContain(data.capability);
    expect(serializedRecord).not.toContain(cookies.session);
    expect(serializedRecord).not.toContain(cookies.recovery);
    expect(JSON.stringify(storedCapability)).not.toContain(data.capability);
  });

  it("returns readiness_blocked with no session, no reservation, and no cookies when readiness is blocked", async () => {
    const harness = createRouteTestRuntime({
      readiness: (input) =>
        makeBlockedReadinessDecision(input.serverNow, "attestation_too_old"),
    });

    const response = await harness.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: DEFAULT_CREATION_REQUEST,
      }),
    );

    const failure = await expectFailure(response, 403, "readiness_blocked");
    expect(failure.error.nextActions).toContain("recheck_readiness");
    expect(setCookieHeaders(response)).toHaveLength(0);
    expect(harness.runtime.repository.sessionCount).toBe(0);
    expect(harness.runtime.repository.capabilityCount).toBe(0);
    expect(harness.readiness.calls.length).toBeGreaterThanOrEqual(1);
  });

  it("returns session_exists for an existing live session without creating a second session", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);

    const sessionRetry = await harness.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: DEFAULT_CREATION_REQUEST,
        cookie: buildCookieHeader(created.sessionCookie),
      }),
    );
    await expectFailure(sessionRetry, 409, "session_exists");
    expect(setCookieHeaders(sessionRetry)).toHaveLength(0);

    const recoveryRetry = await harness.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: DEFAULT_CREATION_REQUEST,
        cookie: buildCookieHeader(undefined, created.recoveryCookie),
      }),
    );
    await expectFailure(recoveryRetry, 409, "session_exists");

    expect(harness.runtime.repository.sessionCount).toBe(1);
    expect(harness.runtime.repository.capabilityCount).toBe(1);
  });

  it("returns malformed_request for invalid JSON, empty bodies, and contract-invalid fields", async () => {
    const harness = createRouteTestRuntime();
    const bodies: string[] = [
      "{not-json",
      "",
      "[]",
      JSON.stringify({ ...DEFAULT_CREATION_REQUEST, unexpected: true }),
      JSON.stringify({ ...DEFAULT_CREATION_REQUEST, durationMinutes: 7 }),
      JSON.stringify({ ...DEFAULT_CREATION_REQUEST, spendCapDollars: 9 }),
      JSON.stringify({ ...DEFAULT_CREATION_REQUEST, cameraSelected: "yes" }),
    ];

    for (const body of bodies) {
      const response = await harness.handlers.createSession(
        buildRequest({
          path: "/api/sessions",
          method: "POST",
          body,
        }),
      );
      await expectFailure(response, 400, "malformed_request");
      expect(setCookieHeaders(response)).toHaveLength(0);
    }
    expect(harness.runtime.repository.sessionCount).toBe(0);
    expect(harness.runtime.repository.capabilityCount).toBe(0);
  });

  it("bounds control bodies at 2 MiB and accepts a body exactly at the bound", async () => {
    const harness = createRouteTestRuntime();
    const base = JSON.stringify(DEFAULT_CREATION_REQUEST);
    const oversized =
      base + " ".repeat(CONTROL_BOUND_BYTES + 1 - base.length);
    const tooLargeResponse = await harness.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: oversized,
      }),
    );
    await expectFailure(tooLargeResponse, 400, "malformed_request");
    expect(harness.runtime.repository.sessionCount).toBe(0);

    const declaredTooLarge = await harness.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: base,
        headers: { "content-length": String(CONTROL_BOUND_BYTES + 1) },
      }),
    );
    await expectFailure(declaredTooLarge, 400, "malformed_request");
    expect(harness.runtime.repository.sessionCount).toBe(0);

    const atBound =
      base + " ".repeat(CONTROL_BOUND_BYTES - base.length);
    const accepted = await harness.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: atBound,
      }),
    );
    await expectSuccess<SessionCreationResponse>(accepted);
    expect(harness.runtime.repository.sessionCount).toBe(1);
  });
});

describe("POST /api/sessions/{id}/commands", () => {
  it("applies select_sources atomically and returns exactly one successor capability", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);

    const response = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: {
          capability: created.capability,
          action: "select_sources",
          payload: {
            sourceSelections: {
              microphone: true,
              camera: false,
              screen: true,
            },
          },
        },
      }),
      created.sessionId,
    );

    const data = await expectSuccess<SessionCommandResponse>(response);
    expect(data.phase).toBe("created");
    expect(data.authorizationGeneration).toBe(1);
    expect(data.state.sourceSelections).toEqual({
      microphone: true,
      camera: false,
      screen: true,
    });
    expect(data.successorCapability).not.toBe(created.capability);
    expect(data.state.authorizationGeneration).toBe(1);

    const oldHash = harness.runtime.repository.capabilityKernel.hash(
      created.capability,
    );
    const successorHash = harness.runtime.repository.capabilityKernel.hash(
      data.successorCapability,
    );
    expect(
      harness.runtime.repository.getCapability(oldHash)?.consumed,
    ).toBe(true);
    expect(
      harness.runtime.repository.getCapability(successorHash)?.consumed,
    ).toBe(false);
    expect(harness.runtime.repository.capabilityCount).toBe(2);
  });

  it("fails closed with invalid_capability for malformed, duplicate, and cross-session capabilities with no mutation", async () => {
    const harness = createRouteTestRuntime({
      generateSessionId: createSeededIdGenerator("session-command-fixture"),
    });
    const first = await createSessionThroughRoute(harness);
    const second = await createSessionThroughRoute(harness);

    const malformed = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(first.sessionCookie),
        body: {
          capability: "sentinel-capability-marker",
          action: "select_sources",
          payload: {
            sourceSelections: {
              microphone: true,
              camera: false,
              screen: false,
            },
          },
        },
      }),
      first.sessionId,
    );
    await expectFailure(malformed, 403, "invalid_capability");

    const accepted = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(first.sessionCookie),
        body: {
          capability: first.capability,
          action: "select_sources",
          payload: {
            sourceSelections: {
              microphone: true,
              camera: false,
              screen: false,
            },
          },
        },
      }),
      first.sessionId,
    );
    const acceptedData = await expectSuccess<SessionCommandResponse>(accepted);

    const duplicate = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(first.sessionCookie),
        body: {
          capability: first.capability,
          action: "select_sources",
          payload: {
            sourceSelections: {
              microphone: true,
              camera: false,
              screen: false,
            },
          },
        },
      }),
      first.sessionId,
    );
    await expectFailure(duplicate, 403, "invalid_capability");

    const crossSession = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${second.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(second.sessionCookie),
        body: {
          capability: acceptedData.successorCapability,
          action: "end_session",
        },
      }),
      second.sessionId,
    );
    await expectFailure(crossSession, 403, "invalid_capability");

    expect(harness.runtime.repository.capabilityCount).toBe(3);
    expect(
      harness.runtime.repository.getCapability(
        harness.runtime.repository.capabilityKernel.hash(second.capability),
      )?.consumed,
    ).toBe(false);
  });

  it("requires the session cookie, binds the session id, and rejects missing or cross-session cookies", async () => {
    const harness = createRouteTestRuntime({
      generateSessionId: createSeededIdGenerator("session-auth-fixture"),
    });
    const first = await createSessionThroughRoute(harness);
    const second = await createSessionThroughRoute(harness);
    const commandBody = {
      capability: first.capability,
      action: "end_session",
    };

    const missing = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/commands`,
        method: "POST",
        body: commandBody,
      }),
      first.sessionId,
    );
    await expectFailure(missing, 404, "session_not_found");

    const recoveryOnly = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(undefined, first.recoveryCookie),
        body: commandBody,
      }),
      first.sessionId,
    );
    await expectFailure(recoveryOnly, 404, "session_not_found");

    const wrongSession = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${second.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(first.sessionCookie),
        body: commandBody,
      }),
      second.sessionId,
    );
    await expectFailure(wrongSession, 404, "session_not_found");

    expect(harness.runtime.repository.capabilityCount).toBe(2);
    expect(
      harness.runtime.repository.getCapability(
        harness.runtime.repository.capabilityKernel.hash(first.capability),
      )?.consumed,
    ).toBe(false);
  });

  it("rejects control bodies over 2 MiB without consuming the capability", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);

    const response = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: "x".repeat(CONTROL_BOUND_BYTES + 1),
      }),
      created.sessionId,
    );

    await expectFailure(response, 400, "malformed_request");
    expect(harness.runtime.repository.capabilityCount).toBe(1);
    expect(
      harness.runtime.repository.getCapability(
        harness.runtime.repository.capabilityKernel.hash(created.capability),
      )?.consumed,
    ).toBe(false);
  });

  it("returns 409 evaluation_not_authorized before settlement without consuming authority", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);

    const response = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: {
          capability: created.capability,
          action: "request_evaluation",
        },
      }),
      created.sessionId,
    );

    const failure = await expectFailure(
      response,
      409,
      "evaluation_not_authorized",
    );
    expect(failure.error.nextActions).toEqual(["none"]);
    expect(harness.runtime.repository.capabilityCount).toBe(1);
    expect(
      harness.runtime.repository.getCapability(
        harness.runtime.repository.capabilityKernel.hash(created.capability),
      )?.consumed,
    ).toBe(false);
  });

  it("returns 429 retry_limit_reached after two participant-requested retries", async () => {
    const harness = createRouteTestRuntime({
      evaluator: createStubEvaluator("throw").evaluator,
    });
    const created = await createSessionThroughRoute(harness);
    await harness.runtime.authority.systemTransition(created.sessionId, {
      type: "usage",
      serverNow: harness.time.clock.nowServer(),
      usageEvent: makeUsageEvent(created.sessionId, { chargeUsd: 0.5 }),
    });
    const ended = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: { capability: created.capability, action: "end_session" },
      }),
      created.sessionId,
    );
    let capability = (await expectSuccess<SessionCommandResponse>(ended))
      .successorCapability;
    expect(
      harness.runtime.authority.finalizeSettlement(created.sessionId)
        .settlementState,
    ).toBe("settled");

    const authorized = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: { capability, action: "request_evaluation" },
      }),
      created.sessionId,
    );
    capability = (await expectSuccess<SessionCommandResponse>(authorized))
      .successorCapability;
    expect(
      (await harness.runtime.authority.runAuthorizedEvaluation(created.sessionId))
        .ok,
    ).toBe(false);

    for (const expectedRetryCount of [1, 2]) {
      const retried = await harness.handlers.command(
        buildRequest({
          path: `/api/sessions/${created.sessionId}/commands`,
          method: "POST",
          cookie: buildCookieHeader(created.sessionCookie),
          body: { capability, action: "retry_evaluation" },
        }),
        created.sessionId,
      );
      const retriedData = await expectSuccess<SessionCommandResponse>(retried);
      expect(retriedData.state.retryCount).toBe(expectedRetryCount);
      capability = retriedData.successorCapability;
      expect(
        (await harness.runtime.authority.runAuthorizedEvaluation(created.sessionId))
          .ok,
      ).toBe(false);
    }

    const exhausted = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: { capability, action: "retry_evaluation" },
      }),
      created.sessionId,
    );
    await expectFailure(exhausted, 429, "retry_limit_reached");
  });
});

describe("GET /api/sessions/{id}/recovery", () => {
  it("returns the authoritative phase and chain head without consuming authority", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);

    const response = await harness.handlers.recovery(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/recovery`,
        cookie: buildCookieHeader(undefined, created.recoveryCookie),
      }),
      created.sessionId,
    );

    const data = await expectSuccess<RecoveryResponse>(response);
    const record = harness.runtime.repository.getSession(created.sessionId);
    expect(record).not.toBeNull();
    expect(data.phase).toBe("created");
    expect(data.capabilityChainHead).toBe(record?.capabilityChainHeadHash);
    expect(harness.runtime.repository.capabilityCount).toBe(1);
    expect(
      harness.runtime.repository.getCapability(
        harness.runtime.repository.capabilityKernel.hash(created.capability),
      )?.consumed,
    ).toBe(false);
  });

  it("authenticates only with the recovery cookie and never crosses sessions", async () => {
    const harness = createRouteTestRuntime({
      generateSessionId: createSeededIdGenerator("session-recovery-fixture"),
    });
    const first = await createSessionThroughRoute(harness);
    const second = await createSessionThroughRoute(harness);

    const missing = await harness.handlers.recovery(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/recovery`,
      }),
      first.sessionId,
    );
    await expectFailure(missing, 404, "session_not_found");

    const sessionCookieOnly = await harness.handlers.recovery(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/recovery`,
        cookie: buildCookieHeader(first.sessionCookie),
      }),
      first.sessionId,
    );
    await expectFailure(sessionCookieOnly, 404, "session_not_found");

    const crossSession = await harness.handlers.recovery(
      buildRequest({
        path: `/api/sessions/${second.sessionId}/recovery`,
        cookie: buildCookieHeader(undefined, first.recoveryCookie),
      }),
      second.sessionId,
    );
    await expectFailure(crossSession, 404, "session_not_found");
  });

  it("rate-limits recovery at 10 requests per minute with recovery_rate_limited", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const request = () =>
      harness.handlers.recovery(
        buildRequest({
          path: `/api/sessions/${created.sessionId}/recovery`,
          cookie: buildCookieHeader(undefined, created.recoveryCookie),
        }),
        created.sessionId,
      );

    for (let index = 0; index < 10; index += 1) {
      await expectSuccess<RecoveryResponse>(await request());
    }
    const limited = await request();
    await expectFailure(limited, 429, "recovery_rate_limited");
    expect(harness.runtime.repository.capabilityCount).toBe(1);
  });
});

describe("GET /api/sessions/{id}/snapshot", () => {
  it("returns the authoritative SnapshotResponse without consuming the capability chain", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);

    const response = await harness.handlers.snapshot(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/snapshot`,
        cookie: buildCookieHeader(created.sessionCookie),
      }),
      created.sessionId,
    );

    const data = await expectSuccess<SnapshotResponse>(response);
    const record = harness.runtime.repository.getSession(created.sessionId);
    expect(data).toEqual({
      phase: "created",
      connectionStateHint: "closed",
      bounds: created.response.bounds,
      elapsedSecondsServer: 0,
      trustedAccruedCents: 0,
      attributableInFlightCents: 0,
      spendCapCents: 300,
      warningReason: "none",
      limitState: "none",
      sourceSelections: created.response.sourceSelections,
      authorizationGeneration: 0,
      capabilityChainHead: record?.capabilityChainHeadHash,
      settlementState: "not_started",
    });
    expect(harness.runtime.repository.capabilityCount).toBe(1);
    expect(
      harness.runtime.repository.getCapability(
        harness.runtime.repository.capabilityKernel.hash(created.capability),
      )?.consumed,
    ).toBe(false);
  });

  it("exposes server-time warning and cutoff through snapshot reconciliation", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const snapshot = () =>
      harness.handlers.snapshot(
        buildRequest({
          path: `/api/sessions/${created.sessionId}/snapshot`,
          cookie: buildCookieHeader(created.sessionCookie),
        }),
        created.sessionId,
      );

    harness.time.advance(480_000);
    const warning = await expectSuccess<SnapshotResponse>(await snapshot());
    expect(warning.elapsedSecondsServer).toBe(480);
    expect(warning.warningReason).toBe("time_80");
    expect(warning.limitState).toBe("warning");

    harness.time.advance(120_000);
    const cutoff = await expectSuccess<SnapshotResponse>(await snapshot());
    expect(cutoff.elapsedSecondsServer).toBe(600);
    expect(cutoff.warningReason).toBe("time_80");
    expect(cutoff.limitState).toBe("cutoff");
    expect(cutoff.phase).toBe("ending");
    expect(cutoff.authorizationGeneration).toBe(1);
    expect(cutoff.settlementState).toBe("settling");
  });

  it("rate-limits snapshot at 12 requests per minute with snapshot_rate_limited", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const request = () =>
      harness.handlers.snapshot(
        buildRequest({
          path: `/api/sessions/${created.sessionId}/snapshot`,
          cookie: buildCookieHeader(created.sessionCookie),
        }),
        created.sessionId,
      );

    for (let index = 0; index < 12; index += 1) {
      await expectSuccess<SnapshotResponse>(await request());
    }
    const limited = await request();
    await expectFailure(limited, 429, "snapshot_rate_limited");
    expect(harness.runtime.repository.capabilityCount).toBe(1);
  });

  it("returns 404 for missing or foreign cookies and 410 session_expired after the absolute expiry", async () => {
    const harness = createRouteTestRuntime({
      generateSessionId: createSeededIdGenerator("session-snapshot-fixture"),
    });
    const first = await createSessionThroughRoute(harness);
    const second = await createSessionThroughRoute(harness);

    const missing = await harness.handlers.snapshot(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/snapshot`,
      }),
      first.sessionId,
    );
    await expectFailure(missing, 404, "session_not_found");

    const crossSession = await harness.handlers.snapshot(
      buildRequest({
        path: `/api/sessions/${second.sessionId}/snapshot`,
        cookie: buildCookieHeader(first.sessionCookie),
      }),
      second.sessionId,
    );
    await expectFailure(crossSession, 404, "session_not_found");

    harness.time.advance(SESSION_MAX_TTL_MS + 1);
    const expired = await harness.handlers.snapshot(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/snapshot`,
        cookie: buildCookieHeader(first.sessionCookie),
      }),
      first.sessionId,
    );
    await expectFailure(expired, 410, "session_expired");
  });
});

describe("POST /api/sessions/{id}/relay", () => {
  it("accepts authorized audio and visual envelopes through the provider adapter", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const generation = created.response.authorizationGeneration;
    harness.runtime.sourceStates.setSourceState(
      created.sessionId,
      "microphone",
      "active",
      generation,
    );
    harness.runtime.sourceStates.setSourceState(
      created.sessionId,
      "camera",
      "active",
      generation,
    );

    const audioResponse = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: generation,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: "audio-payload-marker" },
        },
      }),
      created.sessionId,
    );
    const audio = await expectSuccess<RelayAcceptedResponse>(audioResponse);
    expect(audio).toEqual({ accepted: true, connectionState: "connected" });
    expect(harness.transportCalls.open).toHaveLength(1);
    expect(harness.transportCalls.open[0]).toEqual({
      sessionId: created.sessionId,
      modalities: ["audio", "visual"],
    });
    expect(harness.transportCalls.relay).toHaveLength(1);
    expect(harness.transportCalls.relay[0].envelope).toEqual({
      kind: "audio",
      sourceKind: "microphone",
      authorizationGeneration: generation,
      sequence: 1,
      payload: { mimeType: "audio/webm", data: "audio-payload-marker" },
    });

    const visualResponse = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: {
          kind: "visual",
          sourceKind: "camera",
          authorizationGeneration: generation,
          sequence: 2,
          payload: { mimeType: "image/webp", data: "visual-payload-marker" },
        },
      }),
      created.sessionId,
    );
    await expectSuccess<RelayAcceptedResponse>(visualResponse);
    expect(harness.transportCalls.open).toHaveLength(1);
    expect(harness.transportCalls.relay).toHaveLength(2);

    const snapshotResponse = await harness.handlers.snapshot(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/snapshot`,
        cookie: buildCookieHeader(created.sessionCookie),
      }),
      created.sessionId,
    );
    const snapshot = await expectSuccess<SnapshotResponse>(snapshotResponse);
    expect(snapshot.phase).toBe("active");
    expect(snapshot.connectionStateHint).toBe("connected");
    expect(harness.runtime.repository.capabilityCount).toBe(1);
  });

  it("rejects stale, unselected, malformed, and non-active envelopes with relay_rejected and zero provider transmission", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness, {
      cameraSelected: false,
    });
    harness.runtime.sourceStates.setSourceState(
      created.sessionId,
      "microphone",
      "active",
      created.response.authorizationGeneration,
    );

    const cases: Array<{ readonly label: string; readonly body: unknown }> = [
      {
        label: "stale generation",
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: 9,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: "x" },
        },
      },
      {
        label: "unselected source",
        body: {
          kind: "visual",
          sourceKind: "screen",
          authorizationGeneration: 0,
          sequence: 1,
          payload: { mimeType: "image/webp", data: "x" },
        },
      },
      {
        label: "malformed envelope",
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: 0,
          sequence: 1,
        },
      },
    ];

    for (const testCase of cases) {
      const response = await harness.handlers.relay(
        buildRequest({
          path: `/api/sessions/${created.sessionId}/relay`,
          method: "POST",
          cookie: buildCookieHeader(created.sessionCookie),
          body: testCase.body,
        }),
        created.sessionId,
      );
      await expectFailure(response, 403, "relay_rejected");
    }
    expect(harness.transportCalls.open).toHaveLength(0);
    expect(harness.transportCalls.relay).toHaveLength(0);

    const ended = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: { capability: created.capability, action: "end_session" },
      }),
      created.sessionId,
    );
    await expectSuccess<SessionCommandResponse>(ended);

    const afterEnd = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: 0,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: "x" },
        },
      }),
      created.sessionId,
    );
    await expectFailure(afterEnd, 403, "relay_rejected");
    expect(harness.transportCalls.open).toHaveLength(0);
    expect(harness.transportCalls.relay).toHaveLength(0);

    const nonObject = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: "[]",
      }),
      created.sessionId,
    );
    await expectFailure(nonObject, 400, "malformed_request");
  });

  it("bounds relay bodies at 4 MiB while accepting relay envelopes above the 2 MiB control bound", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const generation = created.response.authorizationGeneration;
    harness.runtime.sourceStates.setSourceState(
      created.sessionId,
      "microphone",
      "active",
      generation,
    );

    const oversized = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: "x".repeat(RELAY_BOUND_BYTES + 1),
      }),
      created.sessionId,
    );
    await expectFailure(oversized, 400, "malformed_request");
    expect(harness.transportCalls.open).toHaveLength(0);
    expect(harness.transportCalls.relay).toHaveLength(0);

    const largePayload = "x".repeat(CONTROL_BOUND_BYTES + 1024);
    const response = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie: buildCookieHeader(created.sessionCookie),
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: generation,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: largePayload },
        },
      }),
      created.sessionId,
    );
    await expectSuccess<RelayAcceptedResponse>(response);
    expect(harness.transportCalls.relay).toHaveLength(1);
  });
});

describe("process-loss stale cookie hardening", () => {
  it("clears stale cookies with Max-Age=0 and returns process_loss on every authenticated route", async () => {
    const origin = createRouteTestRuntime({
      processEpoch: "process-epoch-origin",
      generateSessionId: () => "session-process-loss-fixture",
    });
    const created = await createSessionThroughRoute(origin);
    const nextProcess = createRouteTestRuntime({
      processEpoch: "process-epoch-next",
    });
    const cookie =
      buildCookieHeader(created.sessionCookie, created.recoveryCookie);

    const commandResponse = await nextProcess.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie,
        body: { capability: "sentinel-capability-marker", action: "end_session" },
      }),
      created.sessionId,
    );
    const recoveryResponse = await nextProcess.handlers.recovery(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/recovery`,
        cookie,
      }),
      created.sessionId,
    );
    const snapshotResponse = await nextProcess.handlers.snapshot(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/snapshot`,
        cookie,
      }),
      created.sessionId,
    );
    const relayResponse = await nextProcess.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie,
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: 0,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: "x" },
        },
      }),
      created.sessionId,
    );
    const createResponse = await nextProcess.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        cookie,
        body: DEFAULT_CREATION_REQUEST,
      }),
    );

    for (const response of [
      commandResponse,
      recoveryResponse,
      snapshotResponse,
      relayResponse,
      createResponse,
    ]) {
      await expectFailure(response, 410, "process_loss");
      expectClearedCookies(setCookieHeaders(response));
    }
    expect(nextProcess.runtime.repository.sessionCount).toBe(0);
    expect(nextProcess.runtime.repository.capabilityCount).toBe(0);
    expect(nextProcess.transportCalls.relay).toHaveLength(0);

    const freshAttempt = await nextProcess.handlers.createSession(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: DEFAULT_CREATION_REQUEST,
      }),
    );
    await expectSuccess<SessionCreationResponse>(freshAttempt);
    expect(nextProcess.runtime.repository.sessionCount).toBe(1);
  });

  it("returns a safe 500 internal_error envelope when an unexpected authority failure escapes", async () => {
    const harness: RouteTestHarness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const sentinel = "sentinel-unexpected-authority-failure";
    const failingRuntime = {
      ...harness.runtime,
      authority: {
        recover: async () => {
          throw new Error(sentinel);
        },
      },
    } as unknown as RouteTestHarness["runtime"];
    const failingRecovery = createSessionRecoveryHandler({
      resolveRuntime: () => failingRuntime,
    });

    const response = await failingRecovery(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/recovery`,
        cookie: buildCookieHeader(undefined, created.recoveryCookie),
      }),
      created.sessionId,
    );

    const failure = await expectFailure(response, 500, "internal_error");
    expect(JSON.stringify(failure)).not.toContain(sentinel);
  });
});
