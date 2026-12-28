import { afterEach, describe, expect, it, vi } from "vitest";

import { createCaptureController } from "../../../lib/capture";
import type {
  BrowserMediaEnvironment,
  BrowserMediaStreamLike,
  CaptureAuthorityPort,
  CaptureAuthorizationContext,
} from "../../../lib/capture";
import type {
  RelayAcceptedResponse,
  SessionCommandResponse,
  SnapshotResponse,
} from "../../../lib/contracts";
import { isCurrentReadinessDecision } from "../../../lib/session";
import { ManualScheduler } from "../../../lib/session/scheduler";
import {
  buildCookieHeader,
  buildRequest,
  createRouteTestRuntime,
  createSessionThroughRoute,
  createStubEvidenceReader,
  makeUsageEvent,
  readEnvelope,
} from "./_support/harness";
import type { RouteTestHarness } from "./_support/harness";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function expectSuccess<T>(response: Response): Promise<T> {
  expect(response.status).toBe(200);
  expect(response.headers.get("Cache-Control")).toBe("no-store");
  const body = await readEnvelope<T>(response);
  expect(body.ok).toBe(true);
  if (!body.ok) {
    throw new Error(`Expected success envelope, got ${body.error.code}`);
  }
  return body.data;
}

async function expectFailureCode(
  response: Response,
  expectedStatus: number,
  expectedCode: string,
): Promise<void> {
  expect(response.status).toBe(expectedStatus);
  expect(response.headers.get("Cache-Control")).toBe("no-store");
  const body = await readEnvelope<unknown>(response);
  expect(body.ok).toBe(false);
  if (!body.ok) {
    expect(body.error.code).toBe(expectedCode);
  }
}

function createCaptureHarness(
  harness: RouteTestHarness,
  sessionId: string,
): {
  readonly controller: ReturnType<typeof createCaptureController>;
  readonly media: BrowserMediaEnvironment;
  readonly stoppedTracks: string[];
  readonly notifyAuthorityChanged: () => void;
} {
  const stoppedTracks: string[] = [];
  const microphoneTrack = {
    kind: "audio",
    readyState: "live",
    stop: () => {
      stoppedTracks.push("microphone");
    },
  };
  const cameraTrack = {
    kind: "video",
    readyState: "live",
    stop: () => {
      stoppedTracks.push("camera");
    },
  };
  const media: BrowserMediaEnvironment = {
    requestUserMedia: async (
      source: "microphone" | "camera",
    ): Promise<BrowserMediaStreamLike> => ({
      getTracks: () => [source === "microphone" ? microphoneTrack : cameraTrack],
    }),
    requestDisplayMedia: async (): Promise<BrowserMediaStreamLike> => ({
      getTracks: () => [],
    }),
    getTracks: (stream) => stream.getTracks(),
    stopTrack: (track) => track.stop(),
    subscribeTrackEnded: () => () => {},
  };

  const listeners = new Set<() => void>();
  const authority: CaptureAuthorityPort = {
    readContext: (): CaptureAuthorizationContext | null => {
      const projection =
        harness.runtime.authority.readSessionProjection(sessionId);
      if (projection === null) {
        return null;
      }
      const serverNow = harness.time.clock.nowServer();
      const decision = harness.readiness.verifier.verify({
        durationMinutes: projection.bounds.durationMinutes,
        serverNow,
      });
      return {
        sessionId,
        authorizationGeneration: projection.authorizationGeneration,
        selectionRevision: 0,
        phase: projection.phase,
        capturePermitted: isCurrentReadinessDecision(
          decision,
          projection.bounds.durationMinutes,
          serverNow,
        ),
        sessionAuthorityCurrent: true,
        sourceSelections: projection.sourceSelections,
      };
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
  const controller = createCaptureController({
    media,
    clock: harness.time.clock,
    scheduler: new ManualScheduler(harness.time.clock),
    authority,
  });

  return {
    controller,
    media,
    stoppedTracks,
    notifyAuthorityChanged: () => {
      for (const listener of listeners) {
        listener();
      }
    },
  };
}

describe("end-to-end route trace", () => {
  it("traces create -> capture projection -> relay -> usage warning -> cutoff -> settlement -> evaluation authorization with zero network", async () => {
    const fetchSpy = vi.fn(() => {
      throw new Error("network disabled in deterministic test");
    });
    vi.stubGlobal("fetch", fetchSpy);

    const harness = createRouteTestRuntime({
      evidenceReader: createStubEvidenceReader().reader,
    });
    const created = await createSessionThroughRoute(harness);
    const sessionId = created.sessionId;
    const generation = created.response.authorizationGeneration;
    const cookie = buildCookieHeader(created.sessionCookie);
    const capture = createCaptureHarness(harness, sessionId);

    const microphone = await capture.controller.begin(
      "microphone",
      { trusted: true, userActivationActive: true },
      generation,
      0,
    );
    expect(microphone).toEqual({
      source: "microphone",
      state: "active",
      authorizationGeneration: generation,
      staleDisposed: false,
    });
    const camera = await capture.controller.begin(
      "camera",
      { trusted: true, userActivationActive: true },
      generation,
      0,
    );
    expect(camera.state).toBe("active");
    expect(capture.controller.snapshot().sources).toEqual({
      microphone: "active",
      camera: "active",
      screen: "not_requested",
    });

    harness.runtime.sourceStates.setSourceState(
      sessionId,
      "microphone",
      "active",
      generation,
    );
    harness.runtime.sourceStates.setSourceState(
      sessionId,
      "camera",
      "active",
      generation,
    );

    const audioRelay = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${sessionId}/relay`,
        method: "POST",
        cookie,
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: generation,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: "audio-trace-payload" },
        },
      }),
      sessionId,
    );
    expect(await expectSuccess<RelayAcceptedResponse>(audioRelay)).toEqual({
      accepted: true,
      connectionState: "connected",
    });
    const visualRelay = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${sessionId}/relay`,
        method: "POST",
        cookie,
        body: {
          kind: "visual",
          sourceKind: "camera",
          authorizationGeneration: generation,
          sequence: 2,
          payload: { mimeType: "image/webp", data: "visual-trace-payload" },
        },
      }),
      sessionId,
    );
    await expectSuccess<RelayAcceptedResponse>(visualRelay);
    expect(harness.transportCalls.open).toHaveLength(1);
    expect(harness.transportCalls.relay).toHaveLength(2);
    const activeSnapshot = await expectSuccess<SnapshotResponse>(
      await harness.handlers.snapshot(
        buildRequest({
          path: `/api/sessions/${sessionId}/snapshot`,
          cookie,
        }),
        sessionId,
      ),
    );
    expect(activeSnapshot.phase).toBe("active");
    expect(activeSnapshot.connectionStateHint).toBe("connected");

    await harness.runtime.authority.systemTransition(sessionId, {
      type: "usage",
      serverNow: harness.time.clock.nowServer(),
      usageEvent: makeUsageEvent(sessionId, { chargeUsd: 2.4 }),
    });
    const warningSnapshot = await expectSuccess<SnapshotResponse>(
      await harness.handlers.snapshot(
        buildRequest({
          path: `/api/sessions/${sessionId}/snapshot`,
          cookie,
        }),
        sessionId,
      ),
    );
    expect(warningSnapshot.trustedAccruedCents).toBe(0);
    expect(warningSnapshot.attributableInFlightCents).toBe(240);
    expect(warningSnapshot.spendCapCents).toBe(300);
    expect(warningSnapshot.warningReason).toBe("spend_80");
    expect(warningSnapshot.limitState).toBe("warning");

    await harness.runtime.authority.systemTransition(sessionId, {
      type: "usage",
      serverNow: harness.time.clock.nowServer(),
      usageEvent: makeUsageEvent(sessionId, { chargeUsd: 0.6 }),
    });
    const cutoffSnapshot = await expectSuccess<SnapshotResponse>(
      await harness.handlers.snapshot(
        buildRequest({
          path: `/api/sessions/${sessionId}/snapshot`,
          cookie,
        }),
        sessionId,
      ),
    );
    expect(cutoffSnapshot.limitState).toBe("cutoff");
    expect(cutoffSnapshot.phase).toBe("ending");
    expect(cutoffSnapshot.authorizationGeneration).toBe(generation + 1);
    expect(cutoffSnapshot.settlementState).toBe("settling");

    capture.notifyAuthorityChanged();
    expect(capture.controller.stateOf("microphone")).toBe("blocked");
    expect(capture.controller.stateOf("camera")).toBe("blocked");
    expect(capture.stoppedTracks).toContain("microphone");
    expect(capture.stoppedTracks).toContain("camera");

    const relayAfterCutoff = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${sessionId}/relay`,
        method: "POST",
        cookie,
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: cutoffSnapshot.authorizationGeneration,
          sequence: 3,
          payload: { mimeType: "audio/webm", data: "cutoff-payload" },
        },
      }),
      sessionId,
    );
    await expectFailureCode(relayAfterCutoff, 403, "relay_rejected");
    expect(harness.transportCalls.relay).toHaveLength(2);

    const settlement =
      harness.runtime.authority.finalizeSettlement(sessionId);
    expect(settlement.settlementState).toBe("settled");
    expect(settlement.state.phase).toBe("settled");

    const evaluationCommand = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${sessionId}/commands`,
        method: "POST",
        cookie,
        body: {
          capability: created.capability,
          action: "request_evaluation",
        },
      }),
      sessionId,
    );
    const authorized = await expectSuccess<SessionCommandResponse>(
      evaluationCommand,
    );
    expect(authorized.phase).toBe("evaluation_authorized");
    expect(authorized.state.phase).toBe("evaluation_authorized");
    expect(authorized.state.settlementState).toBe("settled");
    expect(authorized.successorCapability).not.toBe(created.capability);

    const evaluation =
      await harness.runtime.authority.runAuthorizedEvaluation(sessionId);
    expect(evaluation.ok).toBe(true);
    if (evaluation.ok) {
      expect(evaluation.state.phase).toBe("report_ready");
      expect(evaluation.report.sessionId).toBe(sessionId);
    }
    expect(harness.evaluator.calls).toHaveLength(1);
    expect(harness.evaluator.calls[0].evidence).toHaveLength(1);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("authorizes evaluation on an explicitly released session through the commands route", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const cookie = buildCookieHeader(created.sessionCookie);

    const ended = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie,
        body: { capability: created.capability, action: "end_session" },
      }),
      created.sessionId,
    );
    const endedData = await expectSuccess<SessionCommandResponse>(ended);
    expect(endedData.phase).toBe("ending");

    const released = harness.runtime.authority.releaseSession(created.sessionId);
    expect(released.ok).toBe(true);
    if (!released.ok) {
      return;
    }
    expect(released.state.phase).toBe("released");
    expect(released.state.settlementState).toBe("released");

    const authorizedResponse = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie,
        body: {
          capability: endedData.successorCapability,
          action: "request_evaluation",
        },
      }),
      created.sessionId,
    );
    const authorized = await expectSuccess<SessionCommandResponse>(
      authorizedResponse,
    );
    expect(authorized.phase).toBe("evaluation_authorized");
    expect(authorized.state.settlementState).toBe("released");
    expect(harness.evaluator.calls).toHaveLength(0);
  });

  it("blocks evaluation when no supported provider usage settled the reservation", async () => {
    const harness = createRouteTestRuntime();
    const created = await createSessionThroughRoute(harness);
    const cookie = buildCookieHeader(created.sessionCookie);

    const ended = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie,
        body: { capability: created.capability, action: "end_session" },
      }),
      created.sessionId,
    );
    const endedData = await expectSuccess<SessionCommandResponse>(ended);
    const settlement =
      harness.runtime.authority.finalizeSettlement(created.sessionId);
    expect(settlement.settlementState).toBe("blocked_unsettled");
    expect(settlement.state.phase).toBe("blocked");

    const unauthorized = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie,
        body: {
          capability: endedData.successorCapability,
          action: "request_evaluation",
        },
      }),
      created.sessionId,
    );
    await expectFailureCode(unauthorized, 409, "evaluation_not_authorized");
    expect(
      harness.runtime.repository.getCapability(
        harness.runtime.repository.capabilityKernel.hash(
          endedData.successorCapability,
        ),
      )?.consumed,
    ).toBe(false);
  });
});
