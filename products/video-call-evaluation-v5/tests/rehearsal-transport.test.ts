import { describe, expect, it } from "vitest";

import {
  COMPLETED_REPORT_FIXTURE,
  READINESS_SUPPORTED_FIXTURE,
  RECOVERY_RESPONSE_FIXTURE,
  SESSION_COMMAND_RESPONSE_FIXTURE,
  SESSION_CREATION_REQUEST_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
} from "../lib/contracts/fixtures";
import type { ApiFailure, RelayEnvelope } from "../lib/contracts";
import {
  RehearsalTransportError,
  buildSessionCreationRequest,
  createHttpRehearsalTransport,
  isRehearsalTransportError,
  type RehearsalFetch,
} from "../lib/integration/rehearsal-transport";

interface FetchCall {
  readonly url: string;
  readonly init: RequestInit | undefined;
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function recordingFetch(
  handler: (call: FetchCall) => Response | Promise<Response>,
): { readonly fetchImpl: RehearsalFetch; readonly calls: FetchCall[] } {
  const calls: FetchCall[] = [];
  const fetchImpl = (async (
    input: string | URL | Request,
    init?: RequestInit,
  ): Promise<Response> => {
    const url =
      typeof input === "string"
        ? input
        : input instanceof URL
          ? input.toString()
          : input.url;
    const call = { url, init };
    calls.push(call);
    return handler(call);
  }) as unknown as RehearsalFetch;
  return { fetchImpl, calls };
}

function closedFailure(code: ApiFailure["error"]["code"]): ApiFailure {
  return {
    ok: false,
    error: {
      code,
      retryable: false,
      nextActions: ["return_to_setup"],
      message: `fixture ${code}`,
    },
  };
}

describe("participant HTTP transport", () => {
  it("posts readiness and returns only a contract-shaped decision", async () => {
    const { fetchImpl, calls } = recordingFetch(() =>
      jsonResponse(READINESS_SUPPORTED_FIXTURE),
    );
    const transport = createHttpRehearsalTransport(fetchImpl);

    const decision = await transport.requestReadiness(15);

    expect(decision).toEqual(READINESS_SUPPORTED_FIXTURE);
    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe("/api/readiness");
    expect(calls[0].init?.method).toBe("POST");
    expect(calls[0].init?.credentials).toBe("same-origin");
    expect(JSON.parse(String(calls[0].init?.body))).toEqual({
      durationMinutes: 15,
    });
    expect(
      (calls[0].init?.headers as Record<string, string>)["Content-Type"],
    ).toBe("application/json");
  });

  it("fails closed for a contradictory or malformed readiness decision", async () => {
    for (const payload of [
      { ...READINESS_SUPPORTED_FIXTURE, reason: "revoked" },
      { ...READINESS_SUPPORTED_FIXTURE, operatingWindowSeconds: 0 },
      { capturePermitted: "yes" },
      null,
    ]) {
      const { fetchImpl } = recordingFetch(() => jsonResponse(payload));
      const transport = createHttpRehearsalTransport(fetchImpl);
      await expect(transport.requestReadiness(10)).rejects.toMatchObject({
        name: "RehearsalTransportError",
        kind: "malformed",
      });
    }
  });

  it("creates a session with the exact request body and validates the response", async () => {
    const request = buildSessionCreationRequest({
      topic: "  A rehearsal topic  ",
      preset: "  ",
      durationMinutes: 10,
      spendCapDollars: 3,
      sourceSelections: { microphone: true, camera: true, screen: false },
    });
    expect(request).toEqual({
      topic: "A rehearsal topic",
      durationMinutes: 10,
      spendCapDollars: 3,
      cameraSelected: true,
      screenSelected: false,
    });
    expect("preset" in request).toBe(false);

    const { fetchImpl, calls } = recordingFetch(() =>
      jsonResponse({ ok: true, data: SESSION_CREATION_RESPONSE_FIXTURE }),
    );
    const transport = createHttpRehearsalTransport(fetchImpl);

    const created = await transport.createSession(
      SESSION_CREATION_REQUEST_FIXTURE,
    );
    expect(created).toEqual(SESSION_CREATION_RESPONSE_FIXTURE);
    expect(calls[0].url).toBe("/api/sessions");
    expect(calls[0].init?.method).toBe("POST");
    expect(JSON.parse(String(calls[0].init?.body))).toEqual(
      SESSION_CREATION_REQUEST_FIXTURE,
    );

    const bad = recordingFetch(() =>
      jsonResponse({ ok: true, data: { sessionId: 42 } }),
    );
    await expect(
      createHttpRehearsalTransport(bad.fetchImpl).createSession(
        SESSION_CREATION_REQUEST_FIXTURE,
      ),
    ).rejects.toMatchObject({ kind: "malformed" });
  });

  it("sends capability commands on the URL-encoded session path", async () => {
    const { fetchImpl, calls } = recordingFetch(() =>
      jsonResponse({ ok: true, data: SESSION_COMMAND_RESPONSE_FIXTURE }),
    );
    const transport = createHttpRehearsalTransport(fetchImpl);

    const response = await transport.sendCommand("session/fixture 1", {
      capability: "capability-fixture-1",
      action: "request_evaluation",
    });

    expect(response).toEqual(SESSION_COMMAND_RESPONSE_FIXTURE);
    expect(calls[0].url).toBe(
      "/api/sessions/session%2Ffixture%201/commands",
    );
    expect(calls[0].init?.method).toBe("POST");
    expect(JSON.parse(String(calls[0].init?.body))).toEqual({
      capability: "capability-fixture-1",
      action: "request_evaluation",
    });
  });

  it("reads recovery, snapshot, relay acknowledgement, and report contracts", async () => {
    const responses = [
      jsonResponse({ ok: true, data: RECOVERY_RESPONSE_FIXTURE }),
      jsonResponse({ ok: true, data: SNAPSHOT_RESPONSE_FIXTURE }),
      jsonResponse({
        ok: true,
        data: { accepted: true, connectionState: "connected" },
      }),
      jsonResponse({ ok: true, data: COMPLETED_REPORT_FIXTURE }),
    ];
    let index = 0;
    const { fetchImpl, calls } = recordingFetch(() => responses[index++]);
    const transport = createHttpRehearsalTransport(fetchImpl);
    const envelope: RelayEnvelope = {
      kind: "audio",
      sourceKind: "microphone",
      authorizationGeneration: 2,
      sequence: 1,
      payload: { mimeType: "audio/webm", data: "Zml4dHVyZQ==" },
    };

    expect(await transport.getRecovery("session-fixture-1")).toEqual(
      RECOVERY_RESPONSE_FIXTURE,
    );
    expect(await transport.getSnapshot("session-fixture-1")).toEqual(
      SNAPSHOT_RESPONSE_FIXTURE,
    );
    expect(await transport.sendRelay("session-fixture-1", envelope)).toEqual({
      accepted: true,
      connectionState: "connected",
    });
    expect(await transport.getReport("session-fixture-1")).toEqual(
      COMPLETED_REPORT_FIXTURE,
    );

    expect(calls.map((call) => call.url)).toEqual([
      "/api/sessions/session-fixture-1/recovery",
      "/api/sessions/session-fixture-1/snapshot",
      "/api/sessions/session-fixture-1/relay",
      "/api/sessions/session-fixture-1/report",
    ]);
    expect(calls.map((call) => call.init?.method)).toEqual([
      "GET",
      "GET",
      "POST",
      "GET",
    ]);
    expect(JSON.parse(String(calls[2].init?.body))).toEqual(envelope);
  });

  it("rejects a report bound to a different session and malformed relay ack", async () => {
    const wrongSession = recordingFetch(() =>
      jsonResponse({ ok: true, data: COMPLETED_REPORT_FIXTURE }),
    );
    await expect(
      createHttpRehearsalTransport(wrongSession.fetchImpl).getReport(
        "different-session",
      ),
    ).rejects.toMatchObject({ kind: "malformed" });

    const badAck = recordingFetch(() =>
      jsonResponse({ ok: true, data: { accepted: false } }),
    );
    await expect(
      createHttpRehearsalTransport(badAck.fetchImpl).sendRelay(
        "session-fixture-1",
        {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: 1,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: "Zml4dHVyZQ==" },
        },
      ),
    ).rejects.toMatchObject({ kind: "malformed" });
  });

  it("preserves a closed API failure and collapses non-closed failures", async () => {
    const failure = closedFailure("report_expired");
    const apiFailureFetch = recordingFetch(() =>
      jsonResponse(failure, 410),
    );
    const transport = createHttpRehearsalTransport(apiFailureFetch.fetchImpl);
    try {
      await transport.getReport("session-fixture-1");
      throw new Error("expected rejection");
    } catch (error) {
      expect(isRehearsalTransportError(error)).toBe(true);
      if (error instanceof RehearsalTransportError) {
        expect(error.kind).toBe("api");
        expect(error.failure).toEqual(failure);
      }
    }

    const forged = {
      ok: false,
      error: {
        code: "not_a_closed_code",
        retryable: false,
        nextActions: ["not_a_closed_action"],
        message: "sensitive detail",
      },
    };
    const forgedFetch = recordingFetch(() => jsonResponse(forged, 400));
    await expect(
      createHttpRehearsalTransport(forgedFetch.fetchImpl).getSnapshot(
        "session-fixture-1",
      ),
    ).rejects.toMatchObject({
      kind: "malformed",
      failure: {
        error: {
          code: "internal_error",
          retryable: true,
          nextActions: ["none"],
        },
      },
    });
  });

  it("classifies network and unreadable responses without implying success", async () => {
    const networkFetch = (async () => {
      throw new Error("offline");
    }) as unknown as RehearsalFetch;
    await expect(
      createHttpRehearsalTransport(networkFetch).requestReadiness(10),
    ).rejects.toMatchObject({
      kind: "network",
      failure: { error: { code: "internal_error", retryable: true } },
    });

    const unreadableFetch = (async () =>
      new Response("not-json", { status: 500 })) as unknown as RehearsalFetch;
    await expect(
      createHttpRehearsalTransport(unreadableFetch).getSnapshot(
        "session-fixture-1",
      ),
    ).rejects.toMatchObject({ kind: "malformed" });
  });
});
